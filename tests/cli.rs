//! End to end, with a fake `gh` (tests/stub/gh) first on PATH: how gh-as runs a command, and what it prints itself.

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const BIN: &str = env!("CARGO_BIN_EXE_gh-as");
const TESTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests");
const TOKEN: &str = "stub-token-not-real";

/// A new empty folder.
fn scratch() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let name = format!("cli-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    dir
}

/// `gh-as` in an environment that holds the fake gh and nothing of this machine's own setup.
fn gh_as(path_first: &str) -> Command {
    let mut c = Command::new(BIN);
    c.env_clear()
        .env("PATH", format!("{path_first}:{TESTS}/stub:/usr/bin:/bin"))
        .env("HOME", "/nonexistent")
        .env("GH_AS_CONFIG", format!("{TESTS}/fixtures/config.toml"))
        .env("GH_STUB_LOGIN", "ex-ample")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("LC_ALL", "C");
    c
}

fn run<S: AsRef<OsStr>>(args: impl IntoIterator<Item = S>) -> (i32, String, String) {
    seen(gh_as("/nonexistent").args(args).stdin(Stdio::null()).output().unwrap())
}

fn seen(out: Output) -> (i32, String, String) {
    let text = |b: Vec<u8>| String::from_utf8(b).unwrap();
    (out.status.code().unwrap_or(-1), text(out.stdout), text(out.stderr))
}

fn sh(script: &str) -> (i32, String, String) {
    run(["ex-ample", "sh", "-c", script])
}

fn with_input(c: &mut Command, input: &[u8]) -> Output {
    let mut child = c
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    std::thread::scope(|s| {
        s.spawn(move || stdin.write_all(input).unwrap()); // beside the read of the output: a pipe holds only 64 KiB
        child.wait_with_output().unwrap()
    })
}

/// What `program <args>` prints on stdout; it must succeed.
fn out_of(c: &mut Command) -> String {
    let out = c.output().unwrap();
    assert!(out.status.success(), "{c:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn the_exit_status_of_the_command_is_kept() {
    assert_eq!(sh("echo out; echo err >&2"), (0, "out\n".into(), "err\n".into()));
    assert_eq!(sh("exit 7"), (7, "".into(), "".into()));
    let (status, _, err) = sh("kill -TERM $$");
    assert_eq!((status, err.as_str()), (143, "gh-as: sh: signal: 15 (SIGTERM)\n"));
    assert_eq!(sh("kill -INT $$"), (130, "".into(), "".into()));
    assert_eq!(sh("kill -PIPE $$"), (141, "".into(), "".into()));
}

#[test]
fn a_command_that_cannot_start_gives_the_status_of_a_shell() {
    assert_eq!(
        run(["ex-ample", "no-such-command"]),
        (127, "".into(), "gh-as: no-such-command: command not found\n".into())
    );
    assert_eq!(
        run(["ex-ample", ""]),
        (127, "".into(), "gh-as: : command not found\n".into())
    );
    assert_eq!(
        run(["ex-ample", "/no/such"]),
        (127, "".into(), "gh-as: /no/such: No such file or directory\n".into())
    );
    assert_eq!(
        run(["ex-ample", "/usr"]),
        (126, "".into(), "gh-as: /usr: Is a directory\n".into())
    );
    let dir = scratch();
    let file = dir.join("tool");
    let name = file.to_str().unwrap();
    std::fs::write(&file, "#!/no/such/interpreter\n").unwrap();
    assert_eq!(
        run(["ex-ample", name]),
        (126, "".into(), format!("gh-as: {name}: Permission denied\n"))
    );
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        run(["ex-ample", name]),
        (126, "".into(), format!("gh-as: {name}: bad interpreter\n"))
    );
}

#[test]
fn the_arguments_reach_the_command_as_they_are() {
    let odd: Vec<OsString> = [
        &b""[..],
        b"a b",
        b"$(id) `id` ;|&",
        b"*",
        b"-V",
        b"line\nend",
        b"\xff\x01\xc3",
    ]
    .map(|b| OsString::from_vec(b.to_vec()))
    .into();
    let head = ["ex-ample", "sh", "-c", r#"printf '<%s>' "$@""#, "sh"].map(OsString::from);
    let out = gh_as("/nonexistent").args(head).args(&odd).output().unwrap();
    let want: Vec<u8> = odd.iter().flat_map(|a| [b"<", a.as_bytes(), b">"].concat()).collect();
    assert_eq!(out.stdout, want);
}

#[test]
fn stdin_and_a_long_stderr_go_through() {
    let input: Vec<u8> = (0..=255u8).cycle().take(1 << 20).collect();
    let out = with_input(
        gh_as("/nonexistent").args(["ex-ample", "sh", "-c", "tee /dev/stderr"]),
        &input,
    );
    assert!(out.status.success());
    assert!(out.stdout == input && out.stderr == input);
}

#[test]
fn the_token_is_in_the_environment_of_the_command_only() {
    let (_, out, err) = sh("echo $GH_TOKEN $GITHUB_TOKEN; ps -o args= -p $$,$PPID");
    let (tokens, args) = out.split_once('\n').unwrap();
    assert_eq!(tokens, format!("{TOKEN} {TOKEN}"));
    assert!(args.contains("ex-ample") && !args.contains(TOKEN), "{args}");
    assert_eq!(err, "");
    for (status, out, err) in [
        run(["ex-ample", "no-such-command"]),
        run(["ex-ample", "gh", "repo", "view", "a/b"]),
        sh("kill -TERM $$"),
    ] {
        assert!(status != 0 && !out.contains(TOKEN) && !err.contains(TOKEN));
    }
}

#[test]
fn a_not_found_of_gh_gets_the_note() {
    let note = "gh-as: that not-found was answered as 'ex-ample'. A private repo this account cannot see returns 404 too, \
                so this is not proof the target does not exist — ask as the owning account.\n";
    let rest = run(["ex-ample", "gh", "api", "not-found"]);
    assert_eq!(rest.0, 1);
    assert_eq!(rest.2, format!("gh: Not Found (HTTP 404)\n{note}"));
    let graphql = run(["ex-ample", "gh", "repo", "view", "a/b"]);
    assert_eq!(
        graphql.2,
        format!("GraphQL: Could not resolve to a Repository with the name 'a/b'. (repository)\n{note}")
    );
    for no_note in [
        run(["ex-ample", "gh", "api", "forbidden"]),
        run(["ex-ample", "gh", "api", "warns"]),
        sh("echo HTTP 404 >&2; exit 1"),
    ] {
        assert!(!no_note.2.contains("gh-as:"), "{no_note:?}");
    }
}

#[test]
fn a_process_that_the_command_leaves_behind_does_not_hold_gh_as_and_keeps_its_stderr() {
    let dir = scratch();
    let script = "(while [ ! -e go ]; do sleep 0.05; done; echo late >&2; echo $? > late) & echo now >&2";
    let log = std::fs::File::create(dir.join("log")).unwrap();
    let status = gh_as("/nonexistent")
        .args(["ex-ample", "sh", "-c", script])
        .current_dir(&dir)
        .stdout(Stdio::null())
        .stderr(log)
        .status();
    assert!(status.unwrap().success());
    std::fs::write(dir.join("go"), "").unwrap(); // gh-as has ended, and the process it left still waits for this
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    for _ in 0..200 {
        if read("log").ends_with("late\n") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!((read("log").as_str(), read("late").as_str()), ("now\nlate\n", "0\n"));
}

#[test]
fn a_ctrl_c_is_the_commands_to_handle() {
    let interrupt = |script: &str| {
        let mut c = gh_as("/nonexistent");
        let mut child = c
            .args(["ex-ample", "sh", "-c", script])
            .process_group(0)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut ready = [0; 6];
        std::io::Read::read_exact(&mut child.stdout.take().unwrap(), &mut ready).unwrap();
        // SAFETY: the group is the child's own; it has not been waited for, so its id is still its own.
        unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGINT) };
        child.wait().unwrap()
    };
    let handled = interrupt("trap 'exit 7' INT; echo ready; while :; do sleep 0.05; done");
    assert_eq!(handled.code(), Some(7), "{handled}");
    let ended = interrupt("echo ready; exec sleep 30");
    assert_eq!(ended.signal(), Some(libc::SIGINT), "{ended}");
}

#[test]
fn the_accounts() {
    let list = "ex-ample\nother-example (active)\n";
    assert_eq!(run(["--list"]), (0, list.into(), "".into()));
    let known =
        "gh-as: 'nobody' is not an authenticated gh account here. Known:\n  ex-ample\n  other-example (active)\n";
    assert_eq!(run(["nobody", "sh", "-c", "echo ran"]), (2, "".into(), known.into()));
    assert_eq!(run(["--whoami", "ex-ample"]), (0, "ex-ample\n".into(), "".into()));
    assert_eq!(run(["--whoami", "nobody"]).0, 2);
}

#[test]
fn misuse_exits_2_with_the_usage_on_stderr() {
    let (status, usage, err) = run(["--help"]);
    assert!(status == 0 && usage.starts_with("usage: gh-as <login> <command...>") && err.is_empty());
    let none: [&str; 0] = [];
    assert_eq!(run(none), (2, "".into(), usage.clone()));
    assert_eq!(
        run(["ex-ample"]),
        (2, "".into(), format!("gh-as: no command given\n{usage}"))
    );
    for bad in [
        &["--whoami"][..],
        &["--whoami", "a", "b"],
        &["--setup-repo"],
        &["--setup-repo", "--new", "a/b", "c", "d"],
        &["--setup-repo", "--new", "a/b", "-x"],
    ] {
        assert_eq!(run(bad), (2, "".into(), usage.clone()), "{bad:?}");
    }
}

#[test]
fn only_version_tells_of_a_newer_release() {
    let cache = scratch();
    let latest =
        r#"{"format":1,"tools":{"gh-as":{"kind":"binary","version":"99.0.0","commit":"0000000","assets":{}}}}"#;
    std::fs::write(cache.join("latest.json"), latest).unwrap();
    let run = |args: &[&str]| {
        seen(
            gh_as("/nonexistent")
                .env("TOOLS_CACHE_DIR", &cache)
                .args(args)
                .output()
                .unwrap(),
        )
    };
    let (status, out, err) = run(&["--version"]);
    let start = concat!("gh-as ", env!("CARGO_PKG_VERSION"), " (");
    assert!(status == 0 && out.starts_with(start) && err.is_empty(), "{out}{err}");
    assert!(out.ends_with(") (99.0.0 available: tools update)\n"), "{out}");
    for args in [
        &["--list"][..],
        &["--help"],
        &["--whoami", "ex-ample"],
        &["ex-ample", "true"],
        &["nobody", "true"],
        &[],
    ] {
        let (_, out, err) = run(args);
        assert!(!out.contains("99.0.0") && !err.contains("99.0.0"), "{args:?}");
    }
}

#[test]
fn a_reader_that_closed_its_end_of_the_pipe_stops_gh_as_quietly() {
    for (args, status) in [
        (&["--version"][..], 141),
        (&["--help"], 0),
        (&["--list"], 0),
        (&["--setup-repo", "ex-ample", "--undo", "no-such-folder"], 141),
    ] {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let out = gh_as("/nonexistent")
            .args(args)
            .stdout(writer)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
            .wait_with_output()
            .unwrap();
        assert_eq!(seen(out), (status, "".into(), "".into()), "{args:?}");
    }
}

/// The exit status and the stdout of `c`, with a stderr that is a pipe without a reader.
fn with_unread_stderr(c: &mut Command) -> (i32, String) {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let child = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(writer).spawn();
    let (status, out, _) = seen(child.unwrap().wait_with_output().unwrap());
    (status, out)
}

#[test]
fn a_command_whose_stderr_nobody_reads_ends_by_sigpipe() {
    let script = "i=0; while [ $i -lt 500 ]; do echo x >&2; sleep 0.01; i=$((i+1)); done; echo end";
    let ended = with_unread_stderr(gh_as("/nonexistent").args(["ex-ample", "sh", "-c", script]));
    assert_eq!(ended, (141, "".into()));
}

#[test]
fn a_message_that_nobody_reads_gives_the_status_of_the_script() {
    for (args, status) in [
        (&[][..], 2),
        (&["ex-ample"], 141),
        (&["nobody", "true"], 141),
        (&["ex-ample", "no-such-command"], 127),
        (&["--setup-repo", "ex-ample"], 2), // the config below has a bad line
    ] {
        let mut c = gh_as("/nonexistent");
        c.args(args)
            .env("GH_AS_CONFIG", format!("{TESTS}/fixtures/config-single-quote.toml"));
        assert_eq!(with_unread_stderr(&mut c), (status, "".into()), "{args:?}");
    }
}

/// A full disk under `2> log` must not end a push. A limit on the size of a file gives the same kind of write error.
#[test]
fn a_stderr_that_cannot_be_written_does_not_end_the_command() {
    let env = gh_as("/nonexistent");
    let out = Command::new("sh")
        .args(["-c", r#"trap "" XFSZ; ulimit -f 0; exec "$0" "$@""#, BIN])
        .args([
            "ex-ample",
            "sh",
            "-c",
            "echo x >&2; sleep 0.2; echo y >&2; echo end; exit 6",
        ])
        .env_clear()
        .envs(env.get_envs().filter_map(|(key, value)| Some((key, value?))))
        .stdin(Stdio::null())
        .stderr(std::fs::File::create(scratch().join("log")).unwrap())
        .output()
        .unwrap();
    assert_eq!(seen(out), (6, "end\n".into(), "".into()));
}

/// git runs the helper line with the PATH of its caller, which can have neither gh nor gh-as on it.
#[test]
fn git_gets_the_accounts_token_from_the_helper_line() {
    let dir = scratch();
    let (repo, bin, log) = (dir.join("repo"), dir.join("bin"), dir.join("log"));
    std::fs::create_dir(&bin).unwrap();
    std::os::unix::fs::symlink(BIN, bin.join("gh-as")).unwrap();
    let git = |args: &[&str]| {
        let mut c = Command::new("git");
        c.arg("-C")
            .arg(&repo)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        c
    };
    std::fs::create_dir(&repo).unwrap();
    out_of(&mut git(&["init", "-q"]));
    out_of(&mut git(&[
        "remote",
        "add",
        "origin",
        "https://github.com/ex-ample/none.git",
    ]));
    let mut setup = gh_as(bin.to_str().unwrap());
    setup
        .args(["--setup-repo", "ex-ample"])
        .arg(&repo)
        .env("GIT_EXEC_PATH", format!("{TESTS}/stub/exec"))
        .env("GH_REMOTES", &dir);
    assert_eq!(
        setup.output().unwrap().status.code(),
        Some(1),
        "there is no such repo; the helper is written all the same"
    );
    let helper = out_of(&mut git(&[
        "config",
        "--local",
        "--get-all",
        "credential.https://github.com.helper",
    ]));
    let line = format!(
        "!PATH='{TESTS}/stub':\"$PATH\" '{}/gh-as' ex-ample gh auth git-credential",
        bin.display()
    );
    assert_eq!(
        helper,
        format!("\n{line}\n"),
        "an empty entry, then the path as PATH has it, the link kept"
    );

    let mut fill = git(&["credential", "fill"]);
    fill.env("PATH", "/usr/bin:/bin")
        .env("GH_STUB_LOGIN", "ex-ample")
        .env("GH_LOG", &log)
        .env("GIT_TERMINAL_PROMPT", "0");
    let (status, out, err) = seen(with_input(&mut fill, b"protocol=https\nhost=github.com\n\n"));
    assert_eq!((status, err.as_str()), (0, ""));
    assert_eq!(
        out,
        format!("protocol=https\nhost=github.com\nusername=ex-ample\npassword={TOKEN}\n")
    );
    let log = std::fs::read_to_string(log).unwrap();
    assert!(
        log.starts_with("auth token -u ex-ample\nauth git-credential get\n"),
        "{log}"
    );
    assert!(
        log.contains("request: protocol=https\n") && log.contains("request: host=github.com\n"),
        "{log}"
    );
}

#[test]
fn setup_repo_refuses_before_it_touches_a_repo() {
    let dir = scratch();
    let bin = dir.join("it's");
    std::fs::create_dir(&bin).unwrap();
    std::os::unix::fs::symlink(BIN, bin.join("gh-as")).unwrap();
    let out = seen(
        gh_as(bin.to_str().unwrap())
            .args(["--setup-repo", "ex-ample"])
            .current_dir(&dir)
            .output()
            .unwrap(),
    );
    assert!(
        out.0 == 2
            && out
                .2
                .starts_with("gh-as: a path contains a single quote; cannot write a safe helper line: "),
        "{out:?}"
    );
    // git and no gh: --undo works, and a setup says what is missing.
    let tools = dir.join("tools");
    std::fs::create_dir(&tools).unwrap();
    let git = out_of(Command::new("sh").args(["-c", "command -v git"]));
    std::os::unix::fs::symlink(git.trim_end(), tools.join("git")).unwrap();
    let run = |args: &[&str]| {
        seen(
            gh_as("")
                .env("PATH", &tools)
                .args(args)
                .current_dir(&dir)
                .output()
                .unwrap(),
        )
    };
    assert_eq!(
        run(&["--setup-repo", "ex-ample"]),
        (2, "".into(), "gh-as: gh is not on PATH\n".into())
    );
    out_of(Command::new("git").args(["init", "-q"]).arg(dir.join("repo")));
    assert_eq!(
        run(&["--setup-repo", "ex-ample", "--undo", "repo"]),
        (0, "undone  repo\n".into(), "".into())
    );
    assert_eq!(
        run(&["--setup-repo", "ex-ample", "--undo", "no\u{1b}repo"]),
        (1, "FAIL  no\\u{1b}repo: not a git repository\n".into(), "".into())
    );
}
