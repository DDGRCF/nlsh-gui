//! Read-only, bounded queries. The shell's actual cwd determines the root.
use super::*;
use std::path::{Component, Path, PathBuf};

pub fn cwd(pid: Option<u32>) -> io::Result<PathBuf> {
    std::fs::read_link(format!("/proc/{}/cwd", pid.ok_or(io::ErrorKind::NotFound)?))
}
pub fn run(pid: Option<u32>, query: Query) -> Listing {
    let mut list = Listing {
        query,
        ..Default::default()
    };
    if let Err(e) = fill(pid, &mut list) {
        list.error = e.to_string();
    }
    list
}
fn fill(pid: Option<u32>, list: &mut Listing) -> Result<()> {
    let root = cwd(pid)?;
    list.root = root.to_string_lossy().into_owned();
    if list.query.git {
        let mut cmd = Command::new("git");
        cmd.current_dir(&root)
            .args([
                "--no-optional-locks",
                "-c",
                "core.fsmonitor=false",
                "status",
                "--short",
                "--branch",
                "--untracked-files=normal",
            ])
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0);
        let mut child = cmd.spawn()?;
        let mut pipe = child.stdout.take().unwrap();
        let read = thread::spawn(move || {
            let mut data = Vec::new();
            (&mut pipe).take(128 * 1024).read_to_end(&mut data)?;
            io::copy(&mut pipe, &mut io::sink())?;
            Ok::<_, io::Error>(data)
        });
        let start = std::time::Instant::now();
        loop {
            if let Some(status) = child.try_wait()? {
                ensure!(status.success(), "无法读取 Git 仓库");
                break;
            }
            if start.elapsed() > Duration::from_secs(5) {
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
                let _ = child.wait();
                anyhow::bail!("Git 查询超时");
            }
            thread::sleep(Duration::from_millis(30));
        }
        let data = read.join().map_err(|_| anyhow::anyhow!("Git 输出异常"))??;
        list.rows = String::from_utf8_lossy(&data)
            .lines()
            .take(512)
            .map(|s| (s.to_owned(), false))
            .collect();
    } else {
        let mut path = root.clone();
        for c in Path::new(&list.query.path).components() {
            let Component::Normal(part) = c else {
                anyhow::bail!("目录路径无效")
            };
            path.push(part);
            ensure!(path.symlink_metadata()?.is_dir(), "无法打开此目录");
        }
        ensure!(path.canonicalize()?.starts_with(&root), "目录超出范围");
        for entry in std::fs::read_dir(path)?.take(512).flatten() {
            if let Ok(name) = entry.file_name().into_string() {
                list.rows
                    .push((name, entry.file_type().is_ok_and(|t| t.is_dir())));
            }
        }
        list.rows
            .sort_by(|(a, ad), (b, bd)| bd.cmp(ad).then(a.cmp(b)));
    }
    ensure!(cwd(pid)? == root, "工作目录已切换");
    Ok(())
}
