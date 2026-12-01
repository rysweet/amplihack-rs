# Main Branch Commit Protection

The `pre-tool-use` hook denies a Bash command that would commit to the `main`
or `master` branch of a repository. It reads the command line to find each
`git commit` the line runs and the repository each one runs in, and reads
that repository's branch. Text that only mentions committing is not judged.

The protection always runs. No setting or environment variable turns it off,
and `--no-verify` does not get past it. It is a guard rail against agent
mistakes, not a sandbox: the repository's branch protection on the server is
the real boundary.

## What counts as a commit

The hook splits the command line into simple commands with the shell
tokeniser it shares with the tmux guard
(`crates/amplihack-hooks/src/pre_tool_use/shell.rs`), and reads each command
by its program word.

| Program word | How the hook reads it |
|---|---|
| `git` whose subcommand, after git's global options, is `commit` | A commit. Wrappers before it are skipped, so `timeout 5 git commit`, `env GIT_DIR=… git commit` and `sudo git commit` count. |
| `sh`, `bash`, `zsh`, `dash`, `ksh` or `fish` with `-c` (also `-lc` and other clusters) | The operand is read again as a command line, starting from the directory in effect. |
| One of those shells with no `-c` and no script, but with a heredoc of its own | Each heredoc body is read again as a command line. |
| `eval` | Its arguments, joined with spaces, are read again as a command line. |
| `ssh` | The remote command runs on another machine, so no local branch says where it commits. It is not judged. |
| `python`, `node`, `perl`, `ruby` | A commit started from inside them, for example through Python's `subprocess`, is not judged, in line with the check's fail-open handling. |
| `echo`, `printf`, `grep`, `cat`, `jq`, git with a data subcommand (`log`, `show`, `diff`, …) and the other data-only programs | Their arguments are text. `grep -n "git commit" notes.md` is allowed. |
| A function defined earlier on the same line whose body only assigns its arguments and prints them with data-only commands | Its arguments are text, as for `printf`, when a definition is certain to have run before the call and nothing stands before the call but reserved words. A definition that may not have run (`(put() { …; }); put …`), a body that is not a `{ …; }` group (`put() ( … )`), a line that runs `eval`, `source` or `unset`, and an assignment or a wrapper before the call (`GIT_EDITOR=… put`, `command put`) leave the call judged as any other program. |
| Any other program (`xargs`, `find`, `su`, `docker`, an unknown one) | A later word `git` followed by `commit` is a commit. A later word containing the text `git commit` is read again as a command line, and when that finds no commit the word itself is judged as one. |

The bodies of the command substitutions the local shell runs (`$(…)` and
backticks outside single quotes) are read as command lines wherever they
appear, including inside a double-quoted `ssh` argument. Comments and heredoc
bodies given to data-only programs are not read.

## How the repository is found

Each commit is judged by the branch of the repository it runs in.

1. **The base directory.** The hook input's `cwd`, when it names an existing
   directory. Otherwise the hook process's working directory. If neither can
   be read, the branch is read with no directory set, as before.
2. **`cd`.** Each `cd` (or `pushd`) to a literal path moves the directory for
   the commands after it, relative to the directory before it. `cd` with no
   operand, `~` and `~/…` use `HOME`. A `cd` to a path that is not an existing
   directory fails, so it leaves the directory as it was.
3. **`env -C` and `sudo -D`.** These options before `git` move the directory
   for that command only.
4. **`git -C <dir>`.** Each `-C` applies in order, relative to the directory
   the steps above give. `-C ""` changes nothing.
5. **`--git-dir` and `GIT_DIR`.** `--git-dir <dir>`, `--git-dir=<dir>` or a
   `GIT_DIR=<dir>` assignment on the git command gives the repository,
   relative to the directory the steps above give. The branch is read with
   `git --git-dir=<dir> branch --show-current`.

A `cd` counts only when it is certain to have run in the same shell every time
the commit runs:

- `cd x && git commit`, `cd x; git commit`, `cd x` and the commit on separate
  lines, and `(cd x && git commit)` judge the commit in `x`;
- `(cd x); git commit`, `cd x | true; git commit`, `cd x & git commit`,
  `false && cd x; git commit`, `cd x || git commit`,
  `if …; then cd x; fi; git commit` and `f() { cd x; }; git commit` judge the
  commit in both directories, with and without the `cd`, and deny if either
  is on `main` or `master`.

A commit inside a function body runs where the function is called, so it is
judged in every directory the line reaches.

### Directories the text does not give

When the text gives a directory through a variable or another expansion
(`cd "$X"`, `git -C "$dir"`), as `cd -`, through `popd`, as a glob or as
`~user`, the directory is unresolved, and the commit is judged in the base
directory. A later absolute path replaces an unresolved directory, so
`cd "$X" && cd /srv/app && git commit` is judged in `/srv/app`.

### The message

The deny message gives the directory whose branch was read: the working
directory, the git directory when `--git-dir` or `GIT_DIR` gave one, or the
base directory. It never repeats the command.

```text
⛔ Direct commits to 'main' branch are not allowed.
Branch read in: /home/alice/src/app

Commit on a new branch (`git switch -c <name>`) and open a pull request.

This protection cannot be bypassed with --no-verify.
```

## Fallbacks

Where the line may run a commit that this reading cannot see, the hook also
judges the base directory when the text contains `git commit` (after leading
`VAR=value` assignments and `env` are removed), as it did before this
reading:

- the quoting or a heredoc is not complete;
- a shell with no `-c` and no heredoc of its own, which reads a pipe, a
  here-string, a redirection or a script file (`echo 'git commit -m m' | bash`,
  `bash s.sh`);
- `source`, `.`, `xargs` and `parallel`;
- a heredoc whose delimiter is unquoted and whose body contains `$(` or a
  backtick;
- more than 64 KiB of input, more than 4 levels of embedded command lines,
  more than 256 re-reads, or more than 64 commits.

The hook reads at most 16 repositories for one command, and at most 64 `cd`
commands on one line; past those limits the base directory is judged.

The check fails open for each repository it reads. When git is missing, the
directory is not in a repository, HEAD is detached, or `git branch
--show-current` takes more than 5 seconds, that repository is not judged.

## Limits

- `export GIT_DIR=…` or a bare `GIT_DIR=…;` before the commit is not read. The
  commit is judged in its working directory.
- A `cd` inside `eval`, `source` or a function call moves the directory for
  later commands, and the hook does not follow it.
- A substitution is judged from the directory its enclosing text starts in,
  and from the base directory, not from a `cd` earlier on the same line.
- `CDPATH` is not read.
- Remote runners other than `ssh` (`mosh`, `docker exec`, `kubectl exec`) are
  judged by the local directory.
- A word containing `git commit` given to a program the hook does not know
  (`sed`, `awk`, `tee`, `make`) is still judged as a commit.
- Only `main` and `master` are protected. A repository whose default branch
  has another name is not.

## Examples

From a session whose directory is a clone on `main`:

| Command | Result |
|---|---|
| `git commit -m "fix"` | denied |
| `bash -c 'git commit -m "fix"'` | denied |
| `git -C ../feature-clone commit -m "fix"` (on a feature branch) | allowed |
| `cd ../feature-clone && git commit -m "fix"` | allowed |
| `ssh host 'cd /srv/app && git commit -m "fix"'` | allowed |
| `grep -n "git commit" notes.md` | allowed |
| `python3 -c 'print("git commit")'` | allowed |
| `git push origin main` | allowed: only commits are judged |

From a session on a feature branch, `git -C ../main-clone commit -m "fix"`
and `cd ../main-clone && git commit -m "fix"` are denied when `main-clone` is
on `main`.

## Recommended workflow

Commit on a branch and open a pull request:

```bash
git switch -c fix/descriptive-name
git commit -m "fix: describe the change"
git push -u origin fix/descriptive-name
gh pr create --fill
```

## Implementation

- `crates/amplihack-hooks/src/pre_tool_use/commit_target.rs` finds the
  commits on a command line and the repository each one runs in.
- `crates/amplihack-hooks/src/pre_tool_use/git.rs` reads the base directory
  and each repository's branch, and builds the deny message.
- `crates/amplihack-hooks/src/pre_tool_use/shell.rs` is the shared tokeniser,
  with the reading of subshells, groups, functions, branches and and-or lists
  that decides whether a `cd` is certain to have run.

The tests are in `crates/amplihack-hooks/src/pre_tool_use/tests/`:
`pre_tool_use_tests.rs` checks the hook's decisions against two temporary
repositories, and `commit_target_tests.rs` checks the directories the reading
returns.

## Changelog

- Issue #3535 (December 2026): the check reads the repository each commit
  runs in from the command line, judges only `git commit` commands rather than
  any text containing the words, leaves commits inside `ssh` to the remote
  machine, and gives the directory whose branch it read in its message.
- First release: commits are denied when the session's own directory is on
  `main` or `master`.
