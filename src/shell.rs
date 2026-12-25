//! What the shell gave gh-as while it was a bash script: the PATH lookup, `pwd`, `printf %q`. Text is bytes throughout,
//! because an argument or a folder name need not be UTF-8.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

/// `text` as one safe line for a message: a hidden character or a byte that is not UTF-8 becomes a visible escape.
pub fn show(text: impl AsRef<OsStr>) -> String {
    let mut out = String::new();
    for chunk in text.as_ref().as_bytes().utf8_chunks() {
        out += &toolcrates_escape::text(chunk.valid());
        chunk.invalid().iter().for_each(|b| out += &format!("\\x{b:02x}"));
    }
    out
}

/// `command -v <name>`: the first executable file on PATH, else the first file that is not executable. A relative
/// PATH entry gives a relative path, and `~` at the start of an entry is the home folder, as in bash.
pub fn find(name: &OsStr) -> Option<PathBuf> {
    if name.is_empty() || name.as_bytes().contains(&b'/') {
        return None;
    }
    let mut not_executable = None;
    for entry in std::env::split_paths(&std::env::var_os("PATH")?) {
        let dir = match entry.strip_prefix("~") {
            Ok(rest) => PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(rest),
            Err(_) if entry.as_os_str().is_empty() => PathBuf::from("."),
            Err(_) => entry,
        };
        let file = dir.join(name);
        match std::fs::metadata(&file) {
            Ok(m) if m.is_file() && m.permissions().mode() & 0o111 != 0 => return Some(file),
            Ok(m) if m.is_file() => not_executable = not_executable.or(Some(file)),
            _ => {}
        }
    }
    not_executable
}

/// A command that starts the program directly, found as bash finds it, with the name as typed in `argv[0]`.
pub fn command(name: impl AsRef<OsStr>) -> Command {
    let name = name.as_ref();
    let mut c = Command::new(find(name).as_deref().map_or(name, Path::as_os_str));
    c.arg0(name);
    c
}

/// `$(command 2>/dev/null)`: its stdout without the newlines at the end, and whether it succeeded.
pub fn output(c: &mut Command) -> (OsString, bool) {
    let Ok(out) = c.stdin(Stdio::null()).stderr(Stdio::null()).output() else {
        return (OsString::new(), false);
    };
    let mut text = out.stdout;
    while text.last() == Some(&b'\n') {
        text.pop();
    }
    (OsString::from_vec(text), out.status.success())
}

/// `pwd`: the current folder as the caller named it (`$PWD`, links kept), if that still is the current folder.
pub fn pwd() -> PathBuf {
    let id = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
    match std::env::var_os("PWD").map(PathBuf::from) {
        Some(p) if p.is_absolute() && id(&p).is_some() && id(&p) == id(Path::new(".")) => normal(&p),
        _ => std::env::current_dir().unwrap_or_default(),
    }
}

/// `$(cd "$dir" && pwd)`: absolute, with `.` and `..` taken out by name and links kept.
pub fn absolute(dir: &Path) -> PathBuf {
    normal(&pwd().join(dir))
}

fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => drop(out.pop()),
            Component::CurDir => {}
            _ => out.push(part),
        }
    }
    out
}

/// `printf %q`: `text` as one shell word that stands for exactly these bytes.
pub fn quote(text: &OsStr) -> String {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return "''".into();
    }
    if show(text).as_bytes() != bytes {
        return ansi_c(bytes);
    }
    // `show` changed nothing, so the bytes are UTF-8 and hold no control character.
    let mut out = String::new();
    let mut before = None;
    for c in String::from_utf8_lossy(bytes).chars() {
        let special = match c {
            '#' => before.is_none(),
            '~' => matches!(before, None | Some(':' | '=')),
            _ => " !\"$&'()*,;<>?[\\]^`{|}".contains(c),
        };
        if special {
            out.push('\\');
        }
        out.push(c);
        before = Some(c);
    }
    out
}

/// The `$'...'` form, for text that holds a byte the terminal must not get as it is.
fn ansi_c(bytes: &[u8]) -> String {
    let octal = |s: &[u8]| s.iter().map(|b| format!("\\{b:03o}")).collect::<String>();
    let mut out = String::from("$'");
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            let c_text = c.to_string();
            match c {
                '\x07' => out += "\\a",
                '\x08' => out += "\\b",
                '\t' => out += "\\t",
                '\n' => out += "\\n",
                '\x0b' => out += "\\v",
                '\x0c' => out += "\\f",
                '\r' => out += "\\r",
                '\x1b' => out += "\\E",
                '\\' | '\'' => out.extend(['\\', c]),
                _ if show(&c_text) == c_text => out.push(c),
                _ => out += &octal(c_text.as_bytes()),
            }
        }
        out += &octal(chunk.invalid());
    }
    out + "'"
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every expected value is the output of `printf '%q\n'` in bash 5.3.20 with a UTF-8 locale (2026-12-25).
    #[test]
    fn quote_writes_what_bash_writes() {
        for (text, want) in [
            (&b""[..], "''"),
            (b"plain-1.2_x/y+z@%", "plain-1.2_x/y+z@%"),
            (b"a b", "a\\ b"),
            (b"x$(touch y)", "x\\$\\(touch\\ y\\)"),
            (b"a'b\"c\\d", "a\\'b\\\"c\\\\d"),
            (b"!&*,;<>?[]^`{|}", "\\!\\&\\*\\,\\;\\<\\>\\?\\[\\]\\^\\`\\{\\|\\}"),
            (b"#a#", "\\#a#"),
            (b"~a~", "\\~a~"),
            (b"a:~b", "a:\\~b"),
            (b"a=~b", "a=\\~b"),
            ("é ü".as_bytes(), "é\\ ü"),
            (b"a\tb", "$'a\\tb'"),
            (b"a\x1b[1mb c'd\\e", "$'a\\E[1mb c\\'d\\\\e'"),
            (b"\x01\x7f\x07\x08\x0b\x0c\r?", "$'\\001\\177\\a\\b\\v\\f\\r?'"),
            ("\u{202e} x".as_bytes(), "$'\\342\\200\\256 x'"),
            (b"\xff x", "$'\\377 x'"),
        ] {
            assert_eq!(quote(OsStr::from_bytes(text)), want);
        }
    }

    #[test]
    fn show_leaves_plain_text_and_escapes_the_rest() {
        assert_eq!(show("a é 'b' \\"), "a é 'b' \\");
        assert_eq!(show(OsStr::from_bytes(b"a\x1b[2J\nb\xff")), "a\\u{1b}[2J\\nb\\xff");
    }

    #[test]
    fn normal_takes_dots_out_by_name() {
        assert_eq!(normal(Path::new("/a/./b/../c")), Path::new("/a/c"));
        assert_eq!(normal(Path::new("/../a")), Path::new("/a"));
    }
}
