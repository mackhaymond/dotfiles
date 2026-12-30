"""What of a source repo exists only on this Mac. Local git only: never the
network, never a write."""
import os

from common import CheckError, run


def git(folder, *args):
    """(exit code, output lines)."""
    code, out, _ = run(["git", "-C", folder] + list(args), env=dict(os.environ, GIT_OPTIONAL_LOCKS="0"))
    return code, out.splitlines()


def git_lines(folder, *args):
    code, lines = git(folder, *args)
    if code != 0:
        raise CheckError("`git %s` failed" % args[0])
    return lines


def plural(n, one, many):
    return "%d %s" % (n, one if n == 1 else many)


def issue(folder):
    """What is wrong with a source folder, or None. Of the unpushed commits
    only HEAD's count: that is the code the service was built from."""
    if not os.path.isdir(folder):
        return "source folder missing"
    code, remotes = git(folder, "remote")
    if code != 0:
        return "source is not a git repo"
    if not remotes:
        return "source repo has no remote"
    code, unpushed = git(folder, "rev-list", "HEAD", "--not", "--remotes")
    if code != 0:
        return "source repo has no commits"
    return plural(len(unpushed), "commit", "commits") + " not pushed" if unpushed else None


def work_in_progress(folder):
    """The rest that is only here (other branches' commits, stashes,
    uncommitted files) in words; "" when there is none."""
    if git(folder, "rev-parse", "--git-dir")[0] != 0:
        return ""
    has_commits = git(folder, "rev-parse", "--verify", "--quiet", "HEAD")[0] == 0
    pushed_or_head = ["--not", "--remotes"] + (["HEAD"] if has_commits else [])
    commits = set(git_lines(folder, "rev-list", "--branches", *pushed_or_head))
    tips = git_lines(folder, "for-each-ref", "--format=%(objectname)", "refs/heads")
    stashes = git_lines(folder, "stash", "list")
    files = git_lines(folder, "status", "--porcelain", "--untracked-files=all")
    parts = []
    if commits:
        branches = [tip for tip in tips if tip in commits]
        parts.append("%s on %s" % (plural(len(commits), "commit", "commits"),
                                   plural(len(branches), "branch", "branches")))
    if stashes:
        parts.append(plural(len(stashes), "stash", "stashes"))
    if files:
        parts.append(plural(len(files), "changed file", "changed files"))
    return ", ".join(parts)
