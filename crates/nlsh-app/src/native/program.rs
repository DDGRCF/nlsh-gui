//! Desktop launchers often omit user CLI directories from PATH.
use anyhow::{Context, Result};
use std::{
    env,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::OnceLock,
};

static EXTRA: OnceLock<Vec<PathBuf>> = OnceLock::new();

pub(crate) fn user_dirs() -> &'static [PathBuf] {
    EXTRA.get_or_init(|| {
        let Some(home) = env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        else {
            return Vec::new();
        };
        let nvm = env::var_os("NVM_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".nvm"));
        let mut dirs: Vec<_> = [
            ".local/bin",
            "bin",
            ".opencode/bin",
            ".npm-global/bin",
            ".volta/bin",
            ".local/share/pnpm",
            ".bun/bin",
            ".cargo/bin",
        ]
        .map(|p| home.join(p))
        .into();
        dirs.extend(nvm_bin(&nvm));
        dirs
    })
}

// Only consider installed versions matching the user's numeric default.
// Without an unambiguous default, don't switch between multiple runtimes.
fn nvm_bin(root: &Path) -> Option<PathBuf> {
    let default = std::fs::read_to_string(root.join("alias/default")).unwrap_or_default();
    let prefix = default.trim().trim_start_matches('v');
    let mut versions = std::fs::read_dir(root.join("versions/node"))
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let version = name.to_str()?.strip_prefix('v')?;
            if !prefix.is_empty()
                && version != prefix
                && !version.strip_prefix(prefix)?.starts_with('.')
            {
                return None;
            }
            let parts: [u32; 3] = version
                .split('.')
                .map(str::parse)
                .collect::<Result<Vec<_>, _>>()
                .ok()?
                .try_into()
                .ok()?;
            let bin = entry.path().join("bin");
            bin.join("node").is_file().then_some((parts, bin))
        });
    let first = versions.next()?;
    if prefix.is_empty() {
        return versions.next().is_none().then_some(first.1);
    }
    Some(versions.chain([first]).max()?.1)
}

pub(super) fn resolve(program: &mut String, env: &mut Vec<(String, String)>) -> Result<()> {
    let path = env::var_os("PATH").unwrap_or_default();
    let dirs = env::split_paths(&path)
        .filter(|p| p.is_absolute())
        .collect::<Vec<_>>();
    let (exe, extra) = find(program, &dirs, user_dirs()).with_context(|| {
        format!("找不到 Agent 程序 {program}，请检查安装路径或从能运行它的终端启动新会话")
    })?;
    *program = exe.to_str().context("程序路径无效")?.into();
    if let Some(dir) = extra {
        // npm launchers use /usr/bin/env node. Keep their runtime and CLI together.
        let path = env::join_paths(std::iter::once(dir).chain(dirs.iter().map(PathBuf::as_path)))?;
        env.push((
            "PATH".into(),
            path.into_string()
                .map_err(|_| anyhow::anyhow!("PATH 编码无效"))?,
        ));
    }
    Ok(())
}

fn find<'a>(
    program: &str,
    dirs: &[PathBuf],
    extra: &'a [PathBuf],
) -> Option<(PathBuf, Option<&'a Path>)> {
    let executable = |p: &Path| {
        p.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    let path = Path::new(program);
    if path.is_absolute() {
        return executable(path).then(|| (path.into(), None));
    }
    if program.contains('/') {
        return None;
    }
    dirs.iter()
        .map(|p| (p.join(program), None))
        .chain(extra.iter().map(|p| (p.join(program), Some(p.as_path()))))
        .find(|(p, _)| executable(p))
}

#[test]
fn desktop_agent_lookup() {
    let root = std::env::temp_dir().join(format!("nlsh-path-{}", uuid::Uuid::new_v4()));
    let bin = root.join("versions/node/v22.10.0/bin");
    for dir in [&bin, &root.join("versions/node/v22.9.0/bin")] {
        std::fs::create_dir_all(dir).unwrap();
        std::os::unix::fs::symlink("/bin/sh", dir.join("node")).unwrap();
    }
    assert_eq!(nvm_bin(&root), None);
    std::fs::create_dir(root.join("alias")).unwrap();
    std::fs::write(root.join("alias/default"), "v22\n").unwrap();
    assert_eq!(nvm_bin(&root), Some(bin.clone()));
    std::os::unix::fs::symlink("/bin/sh", bin.join("codex")).unwrap();
    std::fs::write(root.join("codex"), "").unwrap();
    let dirs = [root.clone()];
    let extra = [bin.clone()];
    assert_eq!(
        find("codex", &dirs, &extra),
        Some((bin.join("codex"), Some(bin.as_path())))
    );
    assert_eq!(
        find("codex", &extra, &dirs),
        Some((bin.join("codex"), None))
    );
    assert_eq!(find("./codex", &dirs, &extra), None);
    assert_eq!(find("codex", &dirs, &[]), None);
    std::fs::remove_dir_all(root).unwrap();
}
