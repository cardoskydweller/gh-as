//! Runs the command as the account. The token goes into the command's environment and nowhere else. stdin and stdout are
//! the caller's own. stderr goes through a pipe, so that gh-as can see a "not found" that needs a note.

use crate::shell::{command, find, show};
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, Ordering};

/// Set by a ^C. The command gets the same signal and decides; gh-as waits for it, as a shell does.
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

extern "C" fn interrupted(signal: libc::c_int) {
    if signal == libc::SIGINT {
        INTERRUPTED.store(true, Ordering::Relaxed);
    }
}

/// gh-as's exit status for `cmd`, run with `token`.
pub fn run(login: &OsStr, cmd: &[OsString], token: &OsStr) -> i32 {
    for signal in [libc::SIGINT, libc::SIGQUIT] {
        // SAFETY: the handler only stores to an atomic. A handler (unlike an ignored signal) does not reach the command.
        unsafe {
            if libc::signal(signal, interrupted as *const () as libc::sighandler_t) == libc::SIG_IGN {
                libc::signal(signal, libc::SIG_IGN);
            }
        }
    }
    let mut c = command(&cmd[0]);
    c.args(&cmd[1..]).env("GH_TOKEN", token).env("GITHUB_TOKEN", token);
    let mut not_found = NotFound::default();
    let status = match wait_and_copy(c, |bytes| not_found.look(bytes)) {
        Ok(status) => status,
        Err(e) => return not_started(&cmd[0], &e),
    };
    if let Some(signal) = status.signal() {
        if signal == libc::SIGINT && INTERRUPTED.load(Ordering::Relaxed) {
            // SAFETY: plain calls. Ending by the signal tells the caller's shell that the user stopped the command.
            unsafe {
                libc::signal(libc::SIGINT, libc::SIG_DFL);
                libc::raise(libc::SIGINT);
            }
        }
        if signal != libc::SIGINT && signal != libc::SIGPIPE {
            eprintln!("gh-as: {}: {status}", show(&cmd[0]));
        }
        return 128 + signal;
    }
    if !status.success() && cmd[0] == "gh" && not_found.seen {
        eprintln!(
            "gh-as: that not-found was answered as '{}'. A private repo this account cannot see returns 404 too, so \
             this is not proof the target does not exist — ask as the owning account.",
            show(login)
        );
    }
    status.code().unwrap_or(1)
}

/// The command did not start: the statuses of a shell, 127 for a command that is not there and 126 for one that
/// cannot run.
fn not_started(name: &OsStr, e: &std::io::Error) -> i32 {
    let missing = e.kind() == std::io::ErrorKind::NotFound;
    let (why, status) = if !name.as_encoded_bytes().contains(&b'/') && find(name).is_none() {
        ("command not found".into(), 127)
    } else if missing && (find(name).is_some() || Path::new(name).exists()) {
        ("bad interpreter".into(), 126)
    } else if Path::new(name).is_dir() {
        ("Is a directory".into(), 126)
    } else {
        let text = e.to_string();
        (
            text.split(" (os error").next().unwrap_or_default().to_string(),
            if missing { 127 } else { 126 },
        )
    };
    // A closed pipe does not change the status: a shell gives it from a process of its own.
    let _ = writeln!(std::io::stderr(), "gh-as: {}: {why}", show(name));
    status
}

/// Runs `c` and copies its stderr to gh-as's own as it comes; `look` sees every byte that the command wrote.
fn wait_and_copy(mut c: std::process::Command, mut look: impl FnMut(&[u8])) -> std::io::Result<ExitStatus> {
    let (stderr, writer) = std::io::pipe()?;
    let (exited, exit_writer) = std::io::pipe()?;
    let mut child = c.stderr(writer).spawn()?;
    drop(c); // it holds the writer
    // False when the reader of gh-as's own stderr is gone. Any other error (a full disk) leaves the command running.
    let mut copy = |bytes: &[u8]| {
        look(bytes);
        !matches!(std::io::stderr().write_all(bytes), Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe)
    };
    let waiter = std::thread::spawn(move || {
        let status = child.wait();
        drop(exit_writer);
        status
    });
    let (mut buf, mut open) = (vec![0; 64 * 1024], Some(stderr));
    loop {
        let [exit, data] = poll([exited.as_raw_fd(), open.as_ref().map_or(-1, |s| s.as_raw_fd())], -1);
        if exit != 0 {
            break;
        }
        if data != 0
            && let Some(stderr) = &mut open
        {
            let n = stderr.read(&mut buf)?;
            if n == 0 || !copy(&buf[..n]) {
                open = None; // closes the pipe: SIGPIPE ends the command at its next line, as with no gh-as between
            }
        }
    }
    // The command has exited, so all that it wrote is in the pipe now. A process that it left behind can hold the pipe
    // open and write for ever: take what is there, then leave the pipe to a copier of its own.
    if let Some(mut stderr) = open {
        let mut waiting: libc::c_int = 0;
        // SAFETY: FIONREAD writes one int.
        unsafe { libc::ioctl(stderr.as_raw_fd(), libc::FIONREAD, &mut waiting) };
        let mut rest = vec![0; waiting.max(0) as usize];
        stderr.read_exact(&mut rest)?;
        copy(&rest);
        if poll([stderr.as_raw_fd()], 0)[0] & libc::POLLHUP == 0 {
            leave_copier(stderr.as_raw_fd());
        }
    }
    waiter.join().expect("the waiting thread does not panic")
}

/// `poll(2)` for input: what happened on each of `fds`; -1 is an fd to leave out.
fn poll<const N: usize>(fds: [RawFd; N], timeout: libc::c_int) -> [libc::c_short; N] {
    let mut fds = fds.map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    // SAFETY: a pointer to N pollfds and N. An error is EINTR (a signal came): poll again.
    while unsafe { libc::poll(fds.as_mut_ptr(), N as libc::nfds_t, timeout) } < 0 {}
    fds.map(|p| p.revents)
}

/// A process that copies `fd` to stderr until its last writer closes it. Without it, a server that the command started
/// would be ended by SIGPIPE at its next line on stderr.
fn leave_copier(fd: RawFd) {
    // SAFETY: after the fork, the child only makes system calls, on fds that it owns and a buffer on its stack.
    unsafe {
        if libc::fork() == 0 {
            libc::close(0);
            libc::close(1);
            let mut buf = [0u8; 4096];
            loop {
                let n = libc::read(fd, buf.as_mut_ptr().cast(), buf.len());
                if n <= 0 || libc::write(2, buf.as_ptr().cast(), n as usize) != n {
                    libc::_exit(0);
                }
            }
        }
    }
}

/// Finds gh's two ways to say "not found", also when the text is cut over two reads.
#[derive(Default)]
struct NotFound {
    seen: bool,
    tail: Vec<u8>,
}

impl NotFound {
    /// REST says "HTTP 404"; GraphQL (gh repo view, gh pr ...) says "Could not resolve to a Repository".
    const TEXTS: [&str; 4] = [
        "HTTP 404",
        "Could not resolve to a Repository",
        "Could not resolve to a User",
        "Could not resolve to a Organization",
    ];

    fn look(&mut self, bytes: &[u8]) {
        self.tail.extend_from_slice(bytes);
        self.seen |= Self::TEXTS
            .iter()
            .any(|t| self.tail.windows(t.len()).any(|w| w == t.as_bytes()));
        let longest = Self::TEXTS.iter().map(|t| t.len()).max().unwrap_or(0);
        self.tail.drain(..self.tail.len().saturating_sub(longest - 1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_not_found_is_seen_when_it_comes_in_pieces() {
        for text in NotFound::TEXTS {
            let mut n = NotFound::default();
            format!("gh: x\n{text} y").bytes().for_each(|b| n.look(&[b]));
            assert!(n.seen, "{text}");
        }
        let mut n = NotFound::default();
        n.look(b"HTTP 403\nCould not resolve to a Label");
        assert!(!n.seen);
    }
}
