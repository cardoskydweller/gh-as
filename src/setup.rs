//! `--setup-repo`: the user name in a remote URL does not choose the account. gh's credential helper serves the token of
//! the active account, so a plain `git push` fails in a repo that another account owns. A repo-local helper list that
//! starts with '' (it resets the inherited list) and then runs `gh-as <login> gh auth git-credential` makes every git
//! command in that repo ask as `<login>`, with no switch.

use crate::shell::{absolute, command, find, output, pwd, quote, show};
use crate::{config, misuse, token};
use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const KEY: &str = "credential.https://github.com.helper";

/// What the checks before the first write found: the account, the helper line and the commit identity.
struct Account {
    login: OsString,
    token: OsString,
    helper: OsString,
    /// Name and email; None when the config has no complete block.
    identity: Option<(OsString, OsString)>,
    trailer: OsString,
}

/// `--setup-repo <args>`: the exit status.
pub fn setup(args: &[OsString]) -> i32 {
    let (login, rest, new) = match args {
        [] => return misuse(),
        [first, rest @ ..] if first == "--new" => {
            let slug = rest.first().cloned().unwrap_or_default();
            let Some(login) = slug_owner(&slug) else {
                eprintln!(
                    "gh-as: --new wants <owner>/<repo> (letters, digits, - . _), got '{}'",
                    show(&slug)
                );
                return 2;
            };
            if rest.len() > 2 || rest.get(1).is_some_and(|d| d.as_bytes().starts_with(b"-")) {
                return misuse();
            }
            (login, &rest[1..], Some(slug))
        }
        [login, rest @ ..] => (login.clone(), rest, None),
    };
    if new.is_none() && rest.first().is_some_and(|a| a == "--undo") {
        // No account and no gh: --undo must work when gh is gone.
        return each(&rest[1..], undo_repo);
    }
    let Some(account) = Account::read(login, new.is_some()) else {
        return 2;
    };
    let Some(slug) = new else {
        return each(rest, |dir| setup_repo(&account, dir));
    };
    let dir = rest.first().filter(|d| !d.is_empty()).map_or_else(pwd, PathBuf::from);
    i32::from(!(new_repo(&account, &slug, &dir) && setup_repo(&account, &dir)))
}

/// Runs `f` on every directory (default: the repo of the current folder); 1 if one failed.
fn each(dirs: &[OsString], f: impl Fn(&Path) -> bool) -> i32 {
    let mut dirs: Vec<PathBuf> = dirs.iter().map(PathBuf::from).collect();
    if dirs.is_empty() {
        let (top, ok) = output(command("git").args(["rev-parse", "--show-toplevel"]));
        dirs.push(if ok { top.into() } else { pwd() });
    }
    let failed = dirs.iter().filter(|dir| !f(dir)).count();
    i32::from(failed > 0)
}

/// The owner in `<owner>/<repo>`, if both are in the closed character set of GitHub names and the repo is not `.` or
/// `..`. It guards what goes into a URL, a `gh` argument and a printed "Next:" command: a name outside it is never
/// printed as a value there, only as a placeholder.
fn slug_owner(slug: &OsStr) -> Option<OsString> {
    let (owner, repo) = slug.to_str()?.split_once('/')?;
    let safe = |s: &str, more: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || more.contains(c));
    (safe(owner, "-") && !owner.starts_with('-') && safe(repo, "._-") && repo != "." && repo != "..")
        .then(|| owner.into())
}

impl Account {
    /// Every check that needs no repo. None: a message says why, and nothing was written.
    fn read(login: OsString, new: bool) -> Option<Account> {
        let Some(gh) = find(OsStr::new("gh")) else {
            eprintln!("gh-as: gh is not on PATH");
            return None;
        };
        let gh_dir = gh.parent().unwrap_or(Path::new("/")).as_os_str();
        let this = this_program();
        // A shell runs the helper line; a path in single quotes is literal except for a quote itself.
        if [this.as_os_str(), gh_dir].iter().any(|p| p.as_bytes().contains(&b'\'')) {
            let (this, gh_dir) = (show(this), show(gh_dir));
            eprintln!("gh-as: a path contains a single quote; cannot write a safe helper line: {this} {gh_dir}");
            return None;
        }
        // Absolute paths: git runs the helper with the PATH of its caller, and a GUI client, an IDE or a launchd job has
        // neither ~/.local/bin nor Homebrew on it.
        let mut helper = OsString::from("!PATH='");
        for part in [
            gh_dir,
            OsStr::new("':\"$PATH\" '"),
            this.as_os_str(),
            OsStr::new("' "),
            &login,
        ] {
            helper.push(part);
        }
        helper.push(" gh auth git-credential");

        let Some(token) = token(&login) else {
            eprintln!("gh-as: '{}' is not an authenticated gh account here", show(&login));
            return None;
        };
        let path = config::path();
        let text = std::fs::read(&path).unwrap_or_default();
        let value = |key: &str| match config::value(&text, login.as_bytes(), key) {
            Ok(value) => Some(OsString::from(value)),
            Err(line) => {
                // A closed pipe does not change the status here: the script printed this from awk, a process of its own.
                let _ = writeln!(
                    std::io::stderr(),
                    "gh-as: {} line {line}: {key} must be a plain \"double-quoted\" string without backslashes",
                    show(&path)
                );
                None
            }
        };
        let (name, email) = (value("name")?, value("email")?);
        let trailer = if new { value("trailer")? } else { OsString::new() };
        let mut identity = Some((name, email)).filter(|(n, e)| !n.is_empty() && !e.is_empty());
        if identity.is_none() || (new && trailer.is_empty()) {
            // --new creates a repo, so it refuses. A plain --setup-repo writes the helper all the same.
            let what = if new { "refuses" } else { "sets no identity" };
            let mut message = format!(
                "gh-as: {} has no complete block for '{login}', so this {what}. Add it (your own values):\n  \
                 [[accounts]]\n  login = \"{login}\"\n  name = \"<commit author name>\"\n  email = \"<commit author email>\"",
                show(&path),
                login = show(&login),
            );
            if new {
                message += "\n  trailer = \"<board.trailer text, for example Co-Authored-By: ...>\"";
            }
            eprintln!("{message}");
            if new {
                return None;
            }
            identity = None;
        }
        Some(Account {
            login,
            token,
            helper,
            identity,
            trailer,
        })
    }
}

/// The path that the helper line names: gh-as as PATH finds it, links kept, so that the line outlives a new build. Not
/// on PATH: the path that this run was started by.
fn this_program() -> PathBuf {
    let on_path = find(OsStr::new("gh-as"));
    if let Some(p) = on_path.as_ref().filter(|p| p.is_absolute()) {
        return p.clone();
    }
    let started_as = std::env::args_os()
        .next()
        .map(PathBuf::from)
        .filter(|p| p.as_os_str().as_bytes().contains(&b'/'));
    absolute(
        &started_as
            .or(on_path)
            .or_else(|| std::env::current_exe().ok())
            .unwrap_or_default(),
    )
}

fn git(dir: &Path) -> Command {
    let mut c = command("git");
    c.arg("-C").arg(dir);
    c
}

/// Runs it to its end; whether it succeeded.
fn ok(c: &mut Command) -> bool {
    c.status().is_ok_and(|s| s.success())
}

fn origin(dir: &Path) -> (OsString, bool) {
    output(git(dir).args(["remote", "get-url", "origin"]))
}

/// Takes the helper out; false, with the FAIL line, when `dir` is not in a repo.
fn unset_helper(dir: &Path) -> bool {
    if !ok(git(dir)
        .args(["rev-parse", "--git-dir"])
        .stdout(Stdio::null())
        .stderr(Stdio::null()))
    {
        println!("FAIL  {}: not a git repository", show(dir));
        return false;
    }
    ok(git(dir)
        .args(["config", "--local", "--unset-all", KEY])
        .stderr(Stdio::null())); // 5: there was none
    true
}

fn undo_repo(dir: &Path) -> bool {
    let done = unset_helper(dir);
    if done {
        println!("undone  {}", show(dir));
    }
    done
}

fn setup_repo(account: &Account, dir: &Path) -> bool {
    if !unset_helper(dir) {
        return false;
    }
    if let Some((name, email)) = &account.identity {
        ok(git(dir).args(["config", "--local", "user.name"]).arg(name));
        ok(git(dir).args(["config", "--local", "user.email"]).arg(email));
    }
    let (login, shown) = (show(&account.login), show(dir));
    let (url, has_origin) = origin(dir);
    if !has_origin {
        let mut slug = account.login.clone();
        slug.push("/");
        // The folder's name is a guess for the repo's. No guess for a folder that `cd` would not take as it is.
        if !dir.as_os_str().is_empty() && !dir.as_os_str().as_bytes().starts_with(b"-") {
            slug.push(absolute(dir).file_name().unwrap_or_default());
        }
        let slug = slug_owner(&slug).map_or(format!("{login}/<repo>"), |_| show(&slug));
        let quoted = quote(dir.as_os_str());
        println!(
            "FAIL  {shown}: no origin remote. Next: git -C {quoted} remote add origin https://github.com/{slug}.git"
        );
        return false;
    }
    let Some(slug) = github_slug(&url) else {
        println!(
            "SKIP  {shown}: origin is {} (the helper only serves https://github.com)",
            show(&url)
        );
        return true;
    };
    ok(git(dir).args(["config", "--local", KEY, ""]));
    ok(git(dir).args(["config", "--local", "--add", KEY]).arg(&account.helper));
    let proof = ok(git(dir)
        .args(["ls-remote", "-q", "origin", "HEAD"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdout(Stdio::null())
        .stderr(Stdio::null()));
    if proof {
        let identity = if account.identity.is_some() {
            "identity set"
        } else {
            "no identity set"
        };
        println!("ok    {shown}: git asks as {login}; {identity}");
    } else {
        let slug = slug_owner(&slug).map_or("<owner>/<repo>".into(), |_| show(&slug));
        println!(
            "FAIL  {shown}: helper written but ls-remote failed as {login} (left in place; --undo removes it). If the \
             GitHub repo does not exist yet, next: gh-as {login} gh repo create {slug} --private"
        );
    }
    proof
}

/// What stands after `github.com/` in an https URL, without `.git`; None for any other origin.
fn github_slug(url: &OsStr) -> Option<OsString> {
    let rest = url.as_bytes().strip_prefix(b"https://")?;
    let host = b"github.com/";
    let slug = &rest[rest.windows(host.len()).position(|w| w == host)? + host.len()..];
    Some(OsString::from_vec(slug.strip_suffix(b".git").unwrap_or(slug).to_vec()))
}

/// `--new`: the local steps first, then the one GitHub write (the private repo). The helper and its proof are
/// `setup_repo`'s, which runs next.
fn new_repo(account: &Account, slug: &OsStr, dir: &Path) -> bool {
    let (slug, shown) = (show(slug), show(dir));
    let url = format!("https://github.com/{slug}.git");
    if !ok(command("git").args(["init", "-q", "-b", "main"]).arg(dir)) {
        println!("FAIL  {shown}: git init failed");
        return false;
    }
    let (current, _) = origin(dir);
    if current.is_empty() {
        ok(git(dir).args(["remote", "add", "origin", &url]));
    } else if current != *url {
        println!(
            "FAIL  {shown}: origin is already {}, not {url}; nothing was created",
            show(&current)
        );
        return false;
    }
    ok(git(dir)
        .args(["config", "--local", "board.trailer"])
        .arg(&account.trailer));
    let created = ok(command("gh")
        .args(["repo", "create", &slug, "--private"])
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_TOKEN", &account.token)
        .env("GITHUB_TOKEN", &account.token));
    if !created {
        let login = show(&account.login);
        println!(
            "FAIL  {slug}: gh repo create {slug} failed as {login}. If the repo exists already (ask as the owning \
             account), finish with: gh-as --setup-repo {login}. Otherwise fix the cause and run --new again"
        );
        return false;
    }
    println!("created  {slug} (private); origin and board.trailer set in {shown}");
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slug_is_two_github_names() {
        for good in ["a/b", "Ex-Ample/my.tool_1-x", "a/.github", "0/-"] {
            assert_eq!(
                slug_owner(OsStr::new(good)),
                good.split('/').next().map(Into::into),
                "{good}"
            );
        }
        for bad in [
            "", "a", "/b", "a/", "-a/b", "a/.", "a/..", "a/b/c", "a_b/c", "a/b c", "a/b;id", "a/b\n", "é/b", "../x",
        ] {
            assert_eq!(slug_owner(OsStr::new(bad)), None, "{bad:?}");
        }
    }

    #[test]
    fn a_github_origin_gives_its_slug() {
        let slug = |url: &str| github_slug(OsStr::new(url)).map(|s| s.into_string().unwrap());
        assert_eq!(slug("https://github.com/a/b.git"), Some("a/b".into()));
        assert_eq!(slug("https://a@github.com/a/b"), Some("a/b".into()));
        for other in [
            "git@github.com:a/b.git",
            "http://github.com/a/b",
            "https://example.test/a/b",
            "/tmp/github.com/a",
        ] {
            assert_eq!(slug(other), None, "{other}");
        }
    }
}
