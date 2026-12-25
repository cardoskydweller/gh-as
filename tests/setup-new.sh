#!/usr/bin/env bash
# Tests for `--setup-repo` identity, its failure hints and `--new`. A fake `gh` (tests/stub/gh) is first on PATH:
# nothing here writes on GitHub. A local bare repo stands in for each GitHub repo: tests/stub/exec/git-remote-https
# answers git's https transport from it, so `git ls-remote https://github.com/...` runs for real, locally.
# `cargo test` runs this file through tests/suite.rs. GH_AS_BIN names the gh-as to test (default: the release build).
set -uo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
GHAS="${GH_AS_BIN:-$here/target/release/gh-as}"; FIX="$here/tests/fixtures"; STUB="$here/tests/stub"
GITBIN="$(dirname "$(command -v git)")"
mkdir -p "$here/target/setup-new"
S="$(mktemp -d "$here/target/setup-new/t.XXXXXX")"
trap 'rm -rf "$S"' EXIT
mkdir -p "$S/remotes"
# Every git call in this file stops at $S, so a directory that is not a repo never finds the checkout above it.
export GIT_CEILING_DIRECTORIES="$S"

n=0; pass=0; fail=0
ghas() { # runs gh-as with the stub gh, the fake config and the fake GitHub; the case's own log in $GH_LOG
  env -u BOARD_TRAILER PATH="$STUB:$GITBIN:/usr/bin:/bin" GH_AS_CONFIG="${CFG:-$FIX/config.toml}" \
    GH_LOG="$GH_LOG" GH_REMOTES="$S/remotes" GH_STUB_LOGIN=ex-ample \
    GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 GIT_TERMINAL_PROMPT=0 GIT_EXEC_PATH="$STUB/exec" \
    "$GHAS" "$@"
}
newcase() { n=$((n+1)); GH_LOG="$S/gh.$n.log"; : > "$GH_LOG"; CFG=""; unset GH_STUB_FAIL; }
ok() { # name, then a command: pass when it succeeds
  local name=$1; shift
  if "$@"; then pass=$((pass+1)); echo "ok    $name"; else fail=$((fail+1)); echo "FAIL  $name"; fi
}
cfg() { git -C "$1" config --local --get "$2" 2>/dev/null; }
has() { grep -qF -- "$2" <<<"$1"; }
mkrepo() { git init -q "$1" && git -C "$1" remote add origin "https://github.com/$2.git"; }

# 1. --setup-repo sets the repo-local identity from the account's block, and still writes the helper.
newcase; mkrepo "$S/t1" ex-ample/t1; git init -q --bare "$S/remotes/ex-ample/t1.git"
out=$(ghas --setup-repo ex-ample "$S/t1" 2>&1); rc=$?
ok "setup-repo exits 0"                  test $rc -eq 0
ok "setup-repo sets user.name"           test "$(cfg "$S/t1" user.name)" = "Ex Ample"
ok "setup-repo sets user.email"          test "$(cfg "$S/t1" user.email)" = "ex.ample@example.test"
ok "setup-repo still writes the helper"  test "$(git -C "$S/t1" config --local --get-all credential.https://github.com.helper | wc -l | tr -d ' ')" = 2

# 2. --undo removes the helper and leaves the identity.
out=$(ghas --setup-repo ex-ample --undo "$S/t1" 2>&1)
ok "undo removes the helper"             test -z "$(git -C "$S/t1" config --local --get-all credential.https://github.com.helper)"
ok "undo leaves the identity"            test "$(cfg "$S/t1" user.name)" = "Ex Ample"

# 3. An account with no block in the config (no config file at all): --setup-repo works as 0.2.3 did (helper written
# and proved), sets no identity, and warns with the block to add. Exit 0.
newcase; mkrepo "$S/t3" ex-ample/t3; git init -q --bare "$S/remotes/ex-ample/t3.git"; CFG="$S/no-such-config.toml"
out=$(ghas --setup-repo ex-ample "$S/t3" 2>&1); rc=$?
ok "no block: setup-repo exits 0"        test $rc -eq 0
ok "no block: helper still written"      test "$(git -C "$S/t3" config --local --get-all credential.https://github.com.helper | wc -l | tr -d ' ')" = 2
ok "no block: helper still proved"       has "$out" "git asks as ex-ample"
ok "no block: warning shows the block"   has "$out" '[[accounts]]'
ok "no block: warning says no identity"  has "$out" "no identity"
ok "no block: no identity set"           test -z "$(cfg "$S/t3" user.name)$(cfg "$S/t3" user.email)"
# ... but --new creates a repo, so it still refuses without a block, before anything runs.
newcase; CFG="$S/no-such-config.toml"
out=$(ghas --setup-repo --new ex-ample/nb "$S/nb" 2>&1); rc=$?
ok "no block: --new exits 2"             test $rc -eq 2
ok "no block: --new reaches no gh create" test "$(grep -c '^repo create' "$GH_LOG")" = 0
ok "no block: --new makes no directory"  test ! -e "$S/nb"

# 4. No origin: the failure names the next command.
newcase; git init -q "$S/t4"
out=$(ghas --setup-repo ex-ample "$S/t4" 2>&1); rc=$?
ok "no origin exits 1"                   test $rc -eq 1
ok "no origin names git remote add"      has "$out" "remote add origin https://github.com/ex-ample/t4.git"

# 5. An origin whose GitHub repo does not exist: the failure names gh repo create for that repo.
newcase; mkrepo "$S/t5" ex-ample/missing
out=$(ghas --setup-repo ex-ample "$S/t5" 2>&1); rc=$?
ok "missing repo exits 1"                test $rc -eq 1
ok "missing repo names gh repo create"   has "$out" "gh-as ex-ample gh repo create ex-ample/missing --private"

# 5b. A hint prints a folder or repo name only when it is in the closed set that --new takes; any other name becomes a
# placeholder, and the directory is quoted so that pasting the hint runs nothing else.
newcase; mkdir "$S/ev"; phok=1; padd=1
for name in 'my tool' 'x$(touch PWNED)' "a'b"; do
  d="$S/hf/$name"; mkdir -p "$d"; git init -q "$d"
  out=$(ghas --setup-repo ex-ample "$d" 2>&1)
  has "$out" "https://github.com/ex-ample/<repo>.git" || { phok=0; echo "      no placeholder for folder: $name"; }
  hint=${out#*Next: }; hint=${hint//<repo>/r}
  (cd "$S/ev" && eval "$hint") >/dev/null 2>&1
  [ "$(cfg "$d" remote.origin.url)" = "https://github.com/ex-ample/r.git" ] || { padd=0; echo "      pasted hint did not add origin: $name"; }
done
ok "unsafe folder names give <repo>"     test $phok = 1
ok "pasted hint adds the origin"         test $padd = 1
ok "pasted hint runs nothing else"       test ! -e "$S/ev/PWNED"
newcase; mkrepo "$S/ho" 'o/r;touch PWNED2'
out=$(ghas --setup-repo ex-ample "$S/ho" 2>&1); rc=$?
ok "unsafe origin exits 1"               test $rc -eq 1
ok "unsafe origin gives a placeholder"   has "$out" "gh-as ex-ample gh repo create <owner>/<repo> --private"
ok "unsafe origin is not printed"        test "$(grep -c PWNED2 <<<"$out")" = 0

# 6. --new in a fresh directory: init, create (private), remote, helper, identity, board.trailer.
newcase; mkdir "$S/x"
out=$(cd "$S/x" && ghas --setup-repo --new ex-ample/x 2>&1); rc=$?
ok "new exits 0"                         test $rc -eq 0
ok "new creates the repo private"        grep -qxF "repo create ex-ample/x --private" "$GH_LOG"
ok "new makes no other gh write"         test "$(grep -vc '^auth token' "$GH_LOG")" = 1
ok "new sets origin"                     test "$(cfg "$S/x" remote.origin.url)" = "https://github.com/ex-ample/x.git"
ok "new starts on main"                  test "$(git -C "$S/x" symbolic-ref --short HEAD)" = main
ok "new writes the helper"               test "$(git -C "$S/x" config --local --get-all credential.https://github.com.helper | wc -l | tr -d ' ')" = 2
ok "new proves the helper with ls-remote" has "$out" "git asks as ex-ample"
ok "new sets user.name"                  test "$(cfg "$S/x" user.name)" = "Ex Ample"
ok "new sets user.email"                 test "$(cfg "$S/x" user.email)" = "ex.ample@example.test"
ok "new sets board.trailer"              test "$(cfg "$S/x" board.trailer)" = "Co-Authored-By: Stub Model <noreply@example.test>"

# 7. The first commit in that repo carries the author, and a tool that adds the trailer finds it.
GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 git -C "$S/x" commit -q --allow-empty -m "first commit" \
  --trailer "$(cfg "$S/x" board.trailer)"; crc=$?
ok "first commit succeeds"               test $crc -eq 0
ok "first commit has the author"         test "$(git -C "$S/x" log -1 --format='%an|%ae')" = "Ex Ample|ex.ample@example.test"
ok "first commit has the trailer"        has "$(git -C "$S/x" log -1 --format=%B)" "Co-Authored-By: Stub Model <noreply@example.test>"

# 8. gh repo create fails: exit 1, no helper, the failure is named.
newcase; mkdir "$S/f"; export GH_STUB_FAIL=1
out=$(cd "$S/f" && ghas --setup-repo --new ex-ample/f 2>&1); rc=$?
unset GH_STUB_FAIL
ok "failed create exits 1"               test $rc -eq 1
ok "failed create names the failure"     has "$out" "gh repo create ex-ample/f failed"
ok "failed create names the recovery"    has "$out" "gh-as --setup-repo ex-ample"
ok "failed create writes no helper"      test -z "$(git -C "$S/f" config --local --get-all credential.https://github.com.helper)"

# 9. A bad owner/repo is refused before anything runs: no gh create, no directory made.
newcase; badok=1
for bad in '../x' 'a/b/c' 'noslash' '-x/y' 'ex-ample/..' 'ex-ample/x y' 'ex-ample/x;id'; do
  out=$(ghas --setup-repo --new "$bad" "$S/bad" 2>&1); rc=$?
  { [ $rc -eq 2 ] && has "$out" "<owner>/<repo>"; } || { badok=0; echo "      not refused: $bad (rc=$rc)"; }
done
ok "bad owner/repo refused with exit 2"  test $badok = 1
ok "bad owner/repo reaches no gh create" test "$(grep -c '^repo create' "$GH_LOG")" = 0
ok "bad owner/repo makes no directory"   test ! -e "$S/bad"

# 10. --new needs a trailer in the account: refused before anything runs.
newcase; CFG="$FIX/config-notrailer.toml"
out=$(ghas --setup-repo --new ex-ample/nt "$S/nt" 2>&1); rc=$?
ok "no trailer exits 2"                  test $rc -eq 2
ok "no trailer names the key"            has "$out" "trailer"
ok "no trailer reaches no gh create"     test "$(grep -c '^repo create' "$GH_LOG")" = 0
ok "no trailer makes no directory"       test ! -e "$S/nt"

# 11. A directory whose origin is another repo is refused, and the origin stays.
newcase; mkrepo "$S/o" ex-ample/other
out=$(ghas --setup-repo --new ex-ample/o "$S/o" 2>&1); rc=$?
ok "other origin exits 1"                test $rc -eq 1
ok "other origin reaches no gh create"   test "$(grep -c '^repo create' "$GH_LOG")" = 0
ok "other origin is kept"                test "$(cfg "$S/o" remote.origin.url)" = "https://github.com/ex-ample/other.git"

# 12. Config values: only a plain "..." string without backslashes is read. Anything else is refused (exit 2) before a
# repo is touched, and the message names the key and the line. A trailing CR (a CRLF file) is not part of a value.
newcase; mkrepo "$S/c1" ex-ample/c1; CFG="$FIX/config-single-quote.toml"
out=$(ghas --setup-repo ex-ample "$S/c1" 2>&1); rc=$?
ok "single-quoted value exits 2"         test $rc -eq 2
ok "single-quoted value names key, line" has "$out" "line 4: email"
ok "single-quoted value leaves the repo" test -z "$(cfg "$S/c1" user.email)$(cfg "$S/c1" credential.https://github.com.helper)"
newcase; CFG="$FIX/config-backslash.toml"
out=$(ghas --setup-repo --new ex-ample/c2 "$S/c2" 2>&1); rc=$?
ok "backslash value exits 2"             test $rc -eq 2
ok "backslash value names key, line"     has "$out" "line 5: trailer"
ok "backslash value reaches no gh create" test "$(grep -c '^repo create' "$GH_LOG")" = 0
newcase; CFG="$FIX/config-backslash-only.toml"   # a backslash with no quote inside: refused for the backslash alone
out=$(ghas --setup-repo --new ex-ample/c2b "$S/c2b" 2>&1); rc=$?
ok "lone backslash exits 2"              test $rc -eq 2
ok "lone backslash names key, line"      has "$out" "line 5: trailer"
newcase; awk '{printf "%s\r\n", $0}' "$FIX/config.toml" > "$S/crlf.toml"; CFG="$S/crlf.toml"; mkdir "$S/c3"
out=$(ghas --setup-repo --new ex-ample/c3 "$S/c3" 2>&1); rc=$?
ok "CRLF config exits 0"                 test $rc -eq 0
ok "CRLF config: name has no CR"         test "$(cfg "$S/c3" user.name)" = "Ex Ample"
ok "CRLF config: email has no CR"        test "$(cfg "$S/c3" user.email)" = "ex.ample@example.test"
ok "CRLF config: trailer has no CR"      test "$(cfg "$S/c3" board.trailer)" = "Co-Authored-By: Stub Model <noreply@example.test>"

echo "$pass passed, $fail failed"
[ $fail -eq 0 ]
