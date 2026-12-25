//! gh-as: run one command as a named GitHub account, without a change of gh's active account.
//!
//! `gh auth switch` is global to the machine. Every switch needs a switch-back, and a missed one leaves later commands
//! (and other sessions) silently acting as the wrong identity. gh honours GH_TOKEN, and so does its git credential
//! helper, so the token of the named account in the environment of one command is enough for `gh ...`, `git
//! push/fetch/clone` and anything else that reads GH_TOKEN or GITHUB_TOKEN.

mod config;
mod run;
mod setup;
mod shell;

use shell::{command, output, show};
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::process::Stdio;

const USAGE: &str = r#"usage: gh-as <login> <command...>     run the command as that account (gh, git, or anything reading GH_TOKEN)
       gh-as --list                   authenticated accounts, the active one marked
       gh-as --whoami <login>         prove which account the token resolves to
       gh-as --setup-repo <login> [--undo] [<dir>...]
                                      make plain `git push/fetch` in each repo (default: this one) use
                                      <login>'s token, via a repo-local credential helper; proves it with
                                      `git ls-remote`. It also sets the repo-local user.name and user.email from
                                      the account's block in the config. --undo removes the helper again.
       gh-as --setup-repo --new <owner>/<repo> [<dir>]
                                      make <dir> (default: here) a new repo in one go: git init, a private GitHub
                                      repo, origin, the helper, the identity and `git config board.trailer`.
                                      <owner> is the account. Creating the GitHub repo is the one GitHub write.
       gh-as --version | gh-as -V     this tool's semver, and the commit it runs from

Config (~/.config/gh-as/config.toml, or $GH_AS_CONFIG), one block per account:
       [[accounts]]
       login = "<account>"
       name = "<commit author name>"
       email = "<commit author email>"
       trailer = "<board.trailer text>"          # only --new needs this one

Exit status: the command's own; 2 if the account is not authenticated on this machine or on a usage error.
A gh command that fails with HTTP 404 gets a note: as the wrong account, a private repo you cannot see
returns 404 too, so 404 is not evidence that something does not exist.
"#;

fn main() {
    // A closed stdout (`gh-as --list | head -1`) ends gh-as with no panic text; the panic still unwinds.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |i| {
        if !i.to_string().contains("failed printing to stdout") {
            hook(i)
        }
    }));
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let status = std::panic::catch_unwind(|| dispatch(&args)).unwrap_or_else(|panic| {
        // A message found its pipe closed: the status that a shell gives for SIGPIPE.
        let text = panic.downcast_ref::<String>().map_or("", |t| t);
        let closed = text.starts_with("failed printing to std") && text.contains("Broken pipe");
        if closed { 128 + libc::SIGPIPE } else { 101 }
    });
    std::process::exit(status);
}

fn dispatch(args: &[OsString]) -> i32 {
    let Some((first, rest)) = args.split_first() else {
        return misuse();
    };
    // Only the first argument is a flag of gh-as: `gh-as <login> git --version` must reach git.
    // A closed pipe does not change the status of the usage and the list, so their write errors are dropped.
    match first.to_str() {
        Some("-V" | "--version") => print_version(),
        Some("-h" | "--help") => drop(write!(std::io::stdout(), "{USAGE}")),
        Some("--list") => drop(write!(std::io::stdout(), "{}", accounts())),
        Some("--whoami") => {
            let [login] = rest else { return misuse() };
            return run_as(login, &["gh", "api", "user", "-q", ".login"].map(OsString::from));
        }
        Some("--setup-repo") => return setup::setup(rest),
        _ if rest.is_empty() => {
            eprintln!("gh-as: no command given");
            return misuse();
        }
        _ => return run_as(first, rest),
    }
    0
}

fn misuse() -> i32 {
    drop(write!(std::io::stderr(), "{USAGE}"));
    2
}

fn print_version() {
    let notice = toolmanifest::notice("gh-as", env!("CARGO_PKG_VERSION")).map_or(String::new(), |n| format!(" ({n})"));
    let build = match (option_env!("GH_AS_BUILD_SHA"), option_env!("GH_AS_BUILD_DATE")) {
        (Some(sha), Some(date)) => format!("{sha}, {date}"),
        _ => "unknown sha".into(),
    };
    println!("gh-as {} ({build}){notice}", env!("CARGO_PKG_VERSION"));
}

fn run_as(login: &OsStr, cmd: &[OsString]) -> i32 {
    match token(login) {
        Some(token) => run::run(login, cmd, &token),
        None => {
            eprintln!(
                "gh-as: '{}' is not an authenticated gh account here. Known:",
                show(login)
            );
            accounts().lines().for_each(|a| eprintln!("  {a}"));
            2
        }
    }
}

/// The token that gh holds for `login`; None when gh knows no such account, and never another account's.
fn token(login: &OsStr) -> Option<OsString> {
    let (token, _) = output(command("gh").args(["auth", "token", "-u"]).arg(login));
    Some(token).filter(|t| !t.is_empty())
}

/// The accounts of `gh auth status`, one per line, with " (active)" after the active one.
fn accounts() -> String {
    let mut text = Vec::new();
    if let Ok((mut both, out)) = std::io::pipe()
        && let Ok(err) = out.try_clone()
    {
        // One pipe for both: gh has written its status to stdout and, in older versions, to stderr.
        let mut c = command("gh");
        let child = c
            .args(["auth", "status"])
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .spawn();
        drop(c); // it holds the pipe's writers
        if let Ok(mut child) = child {
            let _ = both.read_to_end(&mut text);
            let _ = child.wait();
        }
    }
    listed(&text)
}

fn listed(status: &[u8]) -> String {
    let (mut account, mut out) = (String::new(), String::new());
    for line in status.split(|&b| b == b'\n') {
        let has = |text: &str| line.windows(text.len()).any(|w| w == text.as_bytes());
        if has("Logged in to") {
            // "✓ Logged in to github.com account <login> (keyring)": the last word but one.
            let mut words = line
                .split(|b| matches!(b, b' ' | b'\t'))
                .filter(|w| !w.is_empty())
                .rev();
            account = words
                .nth(1)
                .map(|w| show(<OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(w)))
                .unwrap_or_default();
        }
        for (state, mark) in [("Active account: true", " (active)"), ("Active account: false", "")] {
            if has(state) {
                out += &format!("{account}{mark}\n");
                account.clear();
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `gh auth status` of gh 2.103.3 (2026-12-25), with made-up logins; the last account is one whose token expired.
    const STATUS: &str = "github.com
  ✓ Logged in to github.com account ex-ample (keyring)
  - Active account: true
  - Git operations protocol: https
  - Token: gho_************************************
  - Token scopes: 'gist', 'read:org', 'repo', 'workflow'

  ✓ Logged in to github.com account other-example (/home/x/.config/gh/hosts.yml)
  - Active account: false
  - Git operations protocol: https
  - Token: gho_************************************

  X Failed to log in to github.com account expired-example (keyring)
  - Active account: false
  - The token in keyring is invalid.
";

    #[test]
    fn the_accounts_come_from_gh_auth_status() {
        assert_eq!(listed(STATUS.as_bytes()), "ex-ample (active)\nother-example\n\n");
        assert_eq!(listed(b"You are not logged into any GitHub hosts.\n"), "");
    }

    #[test]
    fn a_control_character_in_the_status_does_not_reach_the_terminal() {
        let status = b"Logged in to github.com account ex\x1b[2Jample (keyring)\nActive account: true\n";
        assert_eq!(listed(status), "ex\\u{1b}[2Jample (active)\n");
    }
}
