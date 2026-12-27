//! Working folder to project.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Project {
    pub path: PathBuf,
    pub name: String,
}

pub fn resolve(cwd: &Path) -> Project {
    let start = if cwd.exists() {
        cwd
    } else {
        without_worktree_part(cwd)
    };
    let found = if start.exists() {
        repository(start)
    } else {
        start.to_path_buf()
    };
    // One spelling per folder, however it was reached.
    let path = fs::canonicalize(&found).unwrap_or(found);
    let name = name(&path);
    Project { path, name }
}

/// Text based, because the folder is gone and may come from another system.
fn without_worktree_part(cwd: &Path) -> &Path {
    const SEPARATORS: [char; 2] = ['/', '\\'];
    let Some(text) = cwd.to_str() else {
        return cwd;
    };
    for (at, separator) in text.match_indices(SEPARATORS) {
        let mut parts = text[at + separator.len()..].split(SEPARATORS);
        let in_worktree = match parts.next() {
            Some(".worktrees") => true,
            Some(".claude" | ".superpowers") => parts.next() == Some("worktrees"),
            _ => false,
        };
        if at > 0 && in_worktree && parts.next().is_some_and(|name| !name.is_empty()) {
            return Path::new(&text[..at]);
        }
    }
    cwd
}

/// The repository `folder` is in, or `folder` itself if it is in none.
fn repository(folder: &Path) -> PathBuf {
    let Some(root) = folder.ancestors().find(|dir| dir.join(".git").exists()) else {
        return folder.to_path_buf();
    };
    main_repository(root).unwrap_or_else(|| root.to_path_buf())
}

/// The main repository, if `root` is a linked worktree. Its `.git` is a file
/// that points to `<main>/.git/worktrees/<name>`.
fn main_repository(root: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(root.join(".git")).ok()?;
    let gitdir = root.join(text.strip_prefix("gitdir:")?.trim());
    let worktrees = gitdir.parent()?;
    let git = worktrees.parent()?;
    if worktrees.file_name()? != "worktrees" || git.file_name()? != ".git" {
        return None;
    }
    git.parent().map(Path::to_path_buf)
}

/// The last folder name, also of a Windows path on another system.
fn name(path: &Path) -> String {
    if let Some(name) = path.file_name().filter(|_| path.exists()) {
        return name.to_string_lossy().into_owned();
    }
    let text = path.to_string_lossy();
    let last = text.split(['/', '\\']).rfind(|part| !part.is_empty());
    last.unwrap_or(&text).to_string()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::{TempDir, tempdir};

    use super::*;

    fn temp() -> (TempDir, PathBuf) {
        let dir = tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        (dir, root)
    }

    fn folder(path: PathBuf) -> PathBuf {
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn repo(path: PathBuf) -> PathBuf {
        folder(path.join(".git"));
        path
    }

    fn linked(path: PathBuf, gitdir: &str) -> PathBuf {
        let path = folder(path);
        fs::write(path.join(".git"), format!("gitdir: {gitdir}\n")).unwrap();
        path
    }

    fn project(path: &Path, name: &str) -> Project {
        Project {
            path: path.to_path_buf(),
            name: name.into(),
        }
    }

    #[test]
    fn subfolder_belongs_to_the_repository_above() {
        let (_dir, root) = temp();
        let main = repo(root.join("repo"));
        let sub = folder(main.join("src").join("deep"));
        assert_eq!(resolve(&sub), project(&main, "repo"));
    }

    #[test]
    fn worktree_with_an_absolute_gitdir_belongs_to_the_main_repository() {
        let (dir, root) = temp();
        let main = repo(root.join("repo"));
        // Not canonical, as in a temporary folder reached through a link.
        let gitdir = dir.path().join("repo/.git/worktrees/a");
        let worktree = linked(root.join("a"), gitdir.to_str().unwrap());
        assert_eq!(resolve(&worktree), project(&main, "repo"));
    }

    #[test]
    fn worktree_with_a_relative_gitdir_belongs_to_the_main_repository() {
        let (_dir, root) = temp();
        let main = repo(root.join("repo"));
        folder(main.join(".git/worktrees/a"));
        let worktree = linked(root.join("a"), "../repo/.git/worktrees/a");
        let sub = folder(worktree.join("src"));
        assert_eq!(resolve(&sub), project(&main, "repo"));
    }

    #[test]
    fn submodule_is_its_own_project() {
        let (_dir, root) = temp();
        let main = repo(root.join("repo"));
        folder(main.join(".git/modules/lib"));
        let module = linked(main.join("lib"), "../.git/modules/lib");
        assert_eq!(resolve(&module), project(&module, "lib"));
    }

    #[test]
    fn unreadable_git_file_is_its_own_project() {
        let (_dir, root) = temp();
        let main = repo(root.join("repo"));
        let odd = folder(main.join("odd"));
        fs::write(odd.join(".git"), [0xff, 0xfe]).unwrap();
        assert_eq!(resolve(&odd), project(&odd, "odd"));
    }

    #[test]
    fn folder_without_a_repository_is_the_project() {
        let (_dir, root) = temp();
        let plain = folder(root.join("plain"));
        assert_eq!(resolve(&plain), project(&plain, "plain"));
    }

    #[cfg(unix)]
    #[test]
    fn link_to_a_folder_gives_the_same_project() {
        let (_dir, root) = temp();
        let main = repo(root.join("repo"));
        let link = root.join("link");
        std::os::unix::fs::symlink(&main, &link).unwrap();
        assert_eq!(resolve(&link), project(&main, "repo"));
    }

    #[test]
    fn missing_worktree_is_named_after_the_repository() {
        for cwd in [
            "/x/repo/.claude/worktrees/a",
            "/x/repo/.superpowers/worktrees/a/src",
            "/x/repo/.worktrees/a",
            r"C:\x\repo\.claude\worktrees\a",
        ] {
            assert_eq!(resolve(Path::new(cwd)).name, "repo", "{cwd}");
        }
    }

    #[test]
    fn missing_folder_that_is_no_worktree_keeps_its_path() {
        for cwd in ["/x/repo/src", "/x/repo/.claude/worktrees"] {
            let path = Path::new(cwd);
            assert_eq!(resolve(path).path, path, "{cwd}");
        }
    }

    #[test]
    fn removed_worktree_gives_the_existing_repository() {
        let (_dir, root) = temp();
        let main = repo(root.join("repo"));
        let gone = main.join(".claude").join("worktrees").join("a");
        assert_eq!(resolve(&gone), project(&main, "repo"));
    }
}
