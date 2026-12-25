//! The account table: `$GH_AS_CONFIG`, else `~/.config/gh-as/config.toml`, one `[[accounts]]` block per login.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

pub fn path() -> PathBuf {
    match std::env::var_os("GH_AS_CONFIG").filter(|p| !p.is_empty()) {
        Some(p) => p.into(),
        None => PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config/gh-as/config.toml"),
    }
}

/// The value of `key` in the first `[[accounts]]` block whose login is `login`; empty when there is no such block or
/// key. A value is a plain "double-quoted" string without backslashes (a CR at the end of the line is dropped). `key`
/// with any other value in that block gives `Err` with its line number.
pub fn value<'a>(text: &'a [u8], login: &[u8], key: &str) -> Result<&'a OsStr, usize> {
    let mut in_account = false;
    let (mut block_login, mut found, mut bad): (&[u8], &[u8], _) = (b"", b"", None);
    // One header more than the file has, so that the last block ends as the others do.
    for (n, line) in text.split(|&b| b == b'\n').chain([&b"["[..]]).enumerate() {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if trim_start(line).starts_with(b"[") {
            if in_account && block_login == login {
                return bad.map_or(Ok(OsStr::from_bytes(found)), Err);
            }
            in_account = trim_start(line).strip_prefix(b"[[accounts]]").is_some_and(ends);
            (block_login, found, bad) = (b"", b"", None);
        } else if in_account && let Some(eq) = line.iter().position(|&b| b == b'=') {
            let (name, value) = (trim(&line[..eq]), plain(&line[eq + 1..]));
            if name == b"login"
                && let Some(v) = value
            {
                block_login = v;
            }
            if name == key.as_bytes() {
                match value {
                    Some(v) => found = v,
                    None => bad = Some(n + 1),
                }
            }
        }
    }
    Ok(OsStr::new(""))
}

/// The text of a `"..."` that holds no quote and no backslash, with at most a comment after it.
fn plain(value: &[u8]) -> Option<&[u8]> {
    let rest = trim_start(value).strip_prefix(b"\"")?;
    let end = rest.iter().position(|&b| b == b'"')?;
    (!rest[..end].contains(&b'\\') && ends(&rest[end + 1..])).then_some(&rest[..end])
}

/// Nothing more on the line, or a comment.
fn ends(rest: &[u8]) -> bool {
    matches!(trim_start(rest).first(), None | Some(b'#'))
}

fn trim_start(s: &[u8]) -> &[u8] {
    &s[s.iter().position(|b| !matches!(b, b' ' | b'\t')).unwrap_or(s.len())..]
}

fn trim(s: &[u8]) -> &[u8] {
    let s = trim_start(s);
    &s[..s.iter().rposition(|b| !matches!(b, b' ' | b'\t')).map_or(0, |i| i + 1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str, key: &str) -> Result<String, usize> {
        value(text.as_bytes(), b"ex-ample", key).map(|v| v.to_str().unwrap().into())
    }

    #[test]
    fn a_value_comes_from_the_first_block_of_the_login() {
        let text = "login = \"ex-ample\"\nname = \"outside\"\n[[accounts]]\nlogin = \"other\"\nname = \"Other\"\n\
                    [[accounts]] # mine\n\tname\t=  \"Ex Ample\" # a comment\nlogin = \"ex-ample\"\n\
                    [[accounts]]\nlogin = \"ex-ample\"\nname = \"Second\"\nemail = \"second\"\n";
        assert_eq!(read(text, "name"), Ok("Ex Ample".into()));
        assert_eq!(
            read(text, "email"),
            Ok("".into()),
            "the first block decides, also when it has no such key"
        );
        assert_eq!(value(text.as_bytes(), b"nobody", "name"), Ok(OsStr::new("")));
    }

    #[test]
    fn a_value_that_is_not_a_plain_string_gives_its_line() {
        for bad in ["'x'", "x", "\"a\\\\b\"", "\"a\" b", "\"a", "\"a\"b\"", "", "[\"a\"]"] {
            let text = format!("[[accounts]]\nlogin = \"ex-ample\"\nname = {bad}\n");
            assert_eq!(read(&text, "name"), Err(3), "{bad}");
            assert_eq!(
                read(&text, "email"),
                Ok("".into()),
                "only the key that is asked for: {bad}"
            );
        }
        assert_eq!(
            read("[[accounts]]\nlogin = \"other\"\nname = 'x'\n", "name"),
            Ok("".into()),
            "another account's block"
        );
    }

    #[test]
    fn crlf_a_last_line_without_a_newline_and_other_tables() {
        let text = "[[accounts]]\r\nlogin = \"ex-ample\"\r\nname = \"Ex Ample\"\r\n[other]\r\nemail = \"no\"";
        assert_eq!(read(text, "name"), Ok("Ex Ample".into()));
        assert_eq!(read(text, "email"), Ok("".into()));
        assert_eq!(
            read("[[accounts]]\nname = \"N\"\nlogin = \"ex-ample\"", "name"),
            Ok("N".into())
        );
        assert_eq!(
            read("[[accounts]]x\nname = \"N\"\nlogin = \"ex-ample\"", "name"),
            Ok("".into())
        );
    }
}
