//! Compile a bounded VS Code task graph before opening a PTY.
use anyhow::{bail, ensure, Context, Result};
use nlsh_policy::shell_quote as quote;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Catalog {
    pub root: PathBuf,
    pub entries: Vec<Entry>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub kind: &'static str,
    pub name: String,
    pub default: bool,
    value: Value,
}
impl Entry {
    pub fn key(&self) -> String {
        format!("{}:{}", self.kind, self.name)
    }
    pub fn file(&self) -> &'static str {
        if self.kind == "任务" {
            "tasks.json"
        } else {
            "launch.json"
        }
    }
}
fn read(path: &Path) -> Result<Value> {
    ensure!(fs::metadata(path)?.len() <= 512 * 1024, "配置超过 512 KiB");
    let raw = fs::read_to_string(path)?;
    let v = jsonc_parser::parse_to_serde_value(
        raw.trim_start_matches('\u{feff}'),
        &Default::default(),
    )?
    .context("空文件")?;
    ensure!(v.is_object(), "需要 JSON 对象");
    Ok(v)
}
fn strings(v: &Value) -> Result<Vec<&str>> {
    if v.is_null() {
        return Ok(vec![]);
    }
    if let Some(s) = v.as_str() {
        return Ok(vec![s]);
    }
    v.as_array()
        .context("需要字符串列表")?
        .iter()
        .map(|s| s.as_str().context("仅支持字符串参数"))
        .collect()
}
impl Catalog {
    pub(super) fn add_running(&mut self, key: &str) {
        let Some((kind, name)) = key.split_once(':') else {
            return;
        };
        let kind = match kind {
            "任务" => "任务",
            "启动" => "启动",
            "组合" => "组合",
            _ => return,
        };
        self.entries.push(Entry {
            kind,
            name: name.into(),
            default: false,
            value: Value::String("配置已移除，仅可查看或停止原进程".into()),
        });
    }
    pub fn discover(cwd: &Path) -> Self {
        let mut c = Self::default();
        for root in cwd.ancestors() {
            let dir = root.join(".vscode");
            for file in ["launch.json", "tasks.json"] {
                let path = dir.join(file);
                if !path.is_file() {
                    continue;
                }
                c.root = root.to_owned();
                if let Err(e) = read(&path).and_then(|v| c.add(file, &v)) {
                    c.entries.push(Entry {
                        kind: if file == "tasks.json" {
                            "任务"
                        } else {
                            "启动"
                        },
                        name: format!("{file} 配置错误"),
                        default: false,
                        value: Value::String(e.to_string()),
                    });
                }
            }
            if !c.root.as_os_str().is_empty() || root.join(".git").exists() {
                break;
            }
        }
        c
    }
    pub(super) fn add(&mut self, file: &str, v: &Value) -> Result<()> {
        for (key, kind, field) in [
            ("configurations", "启动", "name"),
            ("compounds", "组合", "name"),
            ("tasks", "任务", "label"),
        ] {
            if (file == "tasks.json") != (kind == "任务") || v[key].is_null() {
                continue;
            }
            for item in v[key].as_array().context("配置列表格式错误")? {
                let mut value = item.clone();
                if let Some(overrides) = item["linux"].as_object() {
                    value.as_object_mut().unwrap().extend(overrides.clone());
                }
                let name = value[field]
                    .as_str()
                    .filter(|s| !s.trim().is_empty() && !s.contains(char::is_control))
                    .context("缺少有效名称")?
                    .to_owned();
                self.entries.push(Entry {
                    kind,
                    name,
                    default: value["group"]["isDefault"] == true
                        && value["group"]["kind"] == "build",
                    value,
                });
            }
        }
        Ok(())
    }
    pub fn plan(&self, i: usize) -> Result<String> {
        let mut p = Planner {
            catalog: self,
            stack: vec![],
            remaining: 64,
        };
        let cmd = p.step(i)?;
        ensure!(cmd.len() < 96000, "运行计划过长");
        Ok(cmd)
    }
}
struct Planner<'a> {
    catalog: &'a Catalog,
    stack: Vec<usize>,
    remaining: usize,
}
impl Planner<'_> {
    fn named(&mut self, name: &str, kind: &str) -> Result<String> {
        let mut matches = self.catalog.entries.iter().enumerate().filter(|(_, e)| {
            e.kind == kind
                && if name == "${defaultBuildTask}" {
                    e.default
                } else {
                    e.name == name
                }
        });
        let i = matches
            .next()
            .with_context(|| format!("找不到{kind} {name}"))?
            .0;
        ensure!(matches.next().is_none(), "重名{kind} {name}");
        self.step(i)
    }
    fn step(&mut self, i: usize) -> Result<String> {
        ensure!(self.remaining > 0 && self.stack.len() < 16, "任务依赖过多");
        if self.stack.contains(&i) {
            let chain = self
                .stack
                .iter()
                .chain([&i])
                .map(|&index| self.catalog.entries[index].key())
                .collect::<Vec<_>>()
                .join(" → ");
            bail!("检测到循环依赖 {chain}");
        }
        self.remaining -= 1;
        self.stack.push(i);
        let e = self.catalog.entries.get(i).context("未选择配置")?;
        let v = &e.value;
        if let Some(error) = v.as_str() {
            bail!("{error}")
        }
        ensure!(
            self.catalog
                .entries
                .iter()
                .filter(|a| a.kind == e.kind && a.name == e.name)
                .count()
                == 1,
            "配置名称重复"
        );
        ensure!(v["isBackground"] != true, "暂不支持后台就绪检测");
        let mut steps = vec![];
        if e.kind == "任务" {
            ensure!(
                v["preLaunchTask"].is_null() && v["postDebugTask"].is_null(),
                "任务依赖请使用 dependsOn"
            );
            ensure!(
                v["dependsOrder"].is_null()
                    || v["dependsOrder"] == "sequence"
                    || v["dependsOrder"] == "parallel",
                "dependsOrder 需要 sequence 或 parallel"
            );
            let deps = strings(&v["dependsOn"])?
                .into_iter()
                .map(|d| self.named(d, "任务"))
                .collect::<Result<Vec<_>>>()?;
            if !deps.is_empty() {
                steps.push(if v["dependsOrder"] == "sequence" {
                    deps.join(" && ")
                } else {
                    parallel(deps)
                })
            }
        } else {
            ensure!(
                v["dependsOn"].is_null() && v["dependsOrder"].is_null(),
                "启动前的任务请使用 preLaunchTask"
            );
            for field in ["preLaunchTask", "postDebugTask"] {
                ensure!(
                    v[field].is_null() || v[field].is_string(),
                    "{field} 需要任务名称"
                );
            }
            if let Some(name) = v["preLaunchTask"].as_str() {
                steps.push(self.named(name, "任务")?)
            }
        }
        if e.kind == "组合" {
            let parts = strings(&v["configurations"])?
                .into_iter()
                .map(|n| self.named(n, "启动"))
                .collect::<Result<Vec<_>>>()?;
            ensure!(!parts.is_empty(), "组合为空");
            steps.push(parallel(parts))
        } else if e.kind != "任务" || !v["command"].is_null() {
            let cmd = command(&self.catalog.root, v, e.kind == "任务")?;
            let label = quote(&format!("{} · {}", e.kind, e.name));
            let mut body = format!(r#"( printf '\033[36m%s\033[0m\n' {label} >&2; {cmd} )"#);
            if let Some(name) = v["postDebugTask"].as_str() {
                let post = self.named(name, "任务")?;
                body = format!("( {body}; rc=$?; {post}; end=$?; ((rc)) && exit $rc; exit $end )");
            }
            steps.push(body);
        }
        ensure!(!steps.is_empty(), "没有可运行命令");
        self.stack.pop();
        Ok(format!("( {} )", steps.join(" && ")))
    }
}
fn parallel(parts: Vec<String>) -> String {
    if parts.len() == 1 {
        return parts.join("");
    }
    let mut out = String::from("( pids=(); ");
    for cmd in parts {
        out += &format!("{cmd} & pids+=($!); ");
    }
    out + "rc=0; for p in \"${pids[@]}\"; do wait \"$p\" || rc=$?; done; exit $rc )"
}
fn expand(s: &str, root: &Path) -> Result<String> {
    let mut rest = s;
    let mut out = String::new();
    while let Some((prefix, tail)) = rest.split_once("${") {
        out += prefix;
        let (k, left) = tail.split_once('}').context("变量缺少右括号")?;
        match k {
            "workspaceFolder" | "workspaceRoot" | "cwd" => out += &root.to_string_lossy(),
            "workspaceFolderBasename" => {
                out += &root.file_name().context("无目录名")?.to_string_lossy()
            }
            "userHome" => out += &nlsh_core::config::home_dir().to_string_lossy(),
            "pathSeparator" | "/" => out.push('/'),
            _ if k.starts_with("env:") => {
                out += &std::env::var(&k[4..]).with_context(|| format!("未定义 {k}"))?
            }
            _ => bail!("暂不支持变量 {k}"),
        }
        rest = left;
    }
    out += rest;
    ensure!(!out.contains('\0'), "无效参数");
    Ok(out)
}
fn command(root: &Path, v: &Value, task: bool) -> Result<String> {
    let opt = if task { &v["options"] } else { v };
    let arg = |s: &str| expand(s, root).map(|t| quote(&t));
    let cwd = arg(opt["cwd"].as_str().unwrap_or("${workspaceFolder}"))?;
    let mut cmd = format!("( cd -- {cwd} || exit 1; ");
    ensure!(
        opt["envFile"].is_null() && opt["shell"].is_null(),
        "暂不支持 envFile 或自定义 Shell"
    );
    if let Some(env) = opt["env"].as_object() {
        for (k, val) in env {
            ensure!(
                !k.is_empty()
                    && k.bytes().enumerate().all(|(i, b)| b == b'_'
                        || b.is_ascii_alphabetic()
                        || i > 0 && b.is_ascii_digit()),
                "环境变量名无效"
            );
            if val.is_null() {
                cmd += &format!("unset {k}; ")
            } else {
                cmd += &format!(
                    "export {k}={}; ",
                    arg(val.as_str().context("环境变量需要字符串")?)?
                )
            }
        }
    }
    let ty = v["type"].as_str().unwrap_or("");
    let args = |field: &str| {
        strings(&v[field])?
            .into_iter()
            .map(arg)
            .collect::<Result<Vec<_>>>()
    };
    let mut words = vec![];
    if task {
        let executable = v["command"].as_str().context("缺少 command")?;
        match ty {
            "shell" | "" => {
                let mut line = expand(executable, root)?;
                for a in args("args")? {
                    line.push(' ');
                    line += &a
                }
                words.extend(["/bin/bash".into(), "-c".into(), quote(&line)]);
            }
            "process" => words.push(arg(executable)?),
            _ => bail!("暂不支持任务类型 {ty}"),
        }
    } else {
        ensure!(v["request"] == "launch", "仅支持 launch");
        match ty {
            "python" | "debugpy" => words.push(arg(v["python"].as_str().unwrap_or("python3"))?),
            "node" | "pwa-node" => {
                words.push(arg(v["runtimeExecutable"].as_str().unwrap_or("node"))?);
                words.extend(args("runtimeArgs")?)
            }
            "lldb" | "cppdbg" | "cppvsdbg" | "gdb" | "native" => {}
            _ => bail!("暂不支持启动类型 {ty}"),
        }
        if let Some(module) = v["module"]
            .as_str()
            .filter(|_| matches!(ty, "python" | "debugpy"))
        {
            words.extend(["-m".into(), arg(module)?])
        } else if let Some(prog) = v["program"].as_str() {
            words.push(arg(prog)?)
        } else {
            ensure!(
                matches!(ty, "node" | "pwa-node") && words.len() > 1,
                "缺少 program"
            )
        }
    }
    if !task || ty == "process" {
        words.extend(args("args")?)
    }
    Ok(cmd + "exec -- " + &words.join(" ") + " )")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    fn execute(v: Value, t: Value, i: usize) -> std::process::Output {
        let mut c = Catalog {
            root: "/tmp".into(),
            ..Default::default()
        };
        c.add("launch.json", &v).unwrap();
        c.add("tasks.json", &t).unwrap();
        let cmd = c.plan(i).unwrap();
        Command::new("/bin/bash")
            .args(["-c", &cmd])
            .output()
            .unwrap()
    }
    #[test]
    fn resolved_directory_matches_the_editor() {
        let root = PathBuf::from(format!("/tmp/run root-{}", uuid::Uuid::new_v4()));
        let sub = root.join("目录 with spaces");
        fs::create_dir_all(&sub).unwrap();
        let mut catalog = Catalog {
            root: root.clone(),
            ..Default::default()
        };
        catalog
            .add(
                "tasks.json",
                &serde_json::json!({"tasks":[{
                    "label":"pwd","type":"process","command":"/bin/pwd",
                    "options":{"cwd":"${workspaceFolder}/目录 with spaces"}
                }]}),
            )
            .unwrap();
        let output = Command::new("/bin/bash")
            .args(["-c", &catalog.plan(0).unwrap()])
            .output()
            .unwrap();
        fs::remove_dir_all(root).unwrap();
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8(output.stdout).unwrap().lines().last(),
            sub.to_str()
        );
    }
    #[test]
    fn jsonc_nested_root_and_missing_files() {
        let root = PathBuf::from(format!("/tmp/run-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join(".vscode")).unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        assert!(Catalog::discover(&root).entries.is_empty());
        fs::write(
            root.join(".vscode/tasks.json"),
            r#"{// test
 "tasks":[{"label":"a","type":"shell","command":"echo https://example.org",},],}"#,
        )
        .unwrap();
        let c = Catalog::discover(&root.join("src"));
        assert_eq!(c.root, root);
        assert!(c.plan(0).unwrap().contains("https://"));
        fs::remove_dir_all(root).unwrap()
    }
    #[test]
    fn launch_env_quoting_pre_post_and_failure() {
        let launch = serde_json::json!({"configurations":[{"name":"example","type":"lldb","request":"launch","program":"/bin/bash","args":["-c","echo \"$TEST $1 $PWD\"; exit 4","x","$(false) ' arg"],"cwd":"${workspaceFolder}","env":{"TEST":"a b"},"preLaunchTask":"build","postDebugTask":"done"}]});
        let mut t = serde_json::json!({"tasks":[{"label":"build","type":"process","command":"/bin/echo","args":["before"]},{"label":"done","type":"shell","command":"echo after"}]});
        let out = execute(launch.clone(), t.clone(), 0);
        let text = String::from_utf8(out.stdout).unwrap();
        assert_eq!(out.status.code(), Some(4), "{text}");
        assert!(
            text.contains("a b $(false) ' arg /tmp")
                && text.contains("before")
                && text.contains("after"),
            "{text}"
        );
        t["tasks"][0]["command"] = "/bin/false".into();
        let out = execute(launch, t, 0);
        assert!(!out.status.success());
        assert!(!String::from_utf8(out.stdout).unwrap().contains("after"));
    }
    #[test]
    fn reject_cycles_attach_unknown_variables() {
        let mut c = Catalog::default();
        c.add("tasks.json",&serde_json::json!({"tasks":[{"label":"a","dependsOn":"a"},{"label":"b","command":"${command:danger}"}]})).unwrap();
        c.add("launch.json",&serde_json::json!({"configurations":[{"name":"x","request":"attach","type":"node","program":"x"}]})).unwrap();
        for i in 0..3 {
            assert!(c.plan(i).is_err())
        }
    }
    #[test]
    fn parallel_and_sequential() {
        let mut t = serde_json::json!({"tasks":[{"label":"all","dependsOn":["one","two"]},{"label":"one","command":"exit 7"},{"label":"two","command":"echo second"}]});
        let out = execute(Value::Null, t.clone(), 0);
        assert_eq!(out.status.code(), Some(7));
        assert!(String::from_utf8(out.stdout).unwrap().contains("second"));
        t["tasks"][0]["dependsOrder"] = "sequence".into();
        let out = execute(Value::Null, t, 0);
        assert_eq!(out.status.code(), Some(7));
        assert!(!String::from_utf8(out.stdout).unwrap().contains("second"));
    }

    #[test]
    fn launch_with_sequential_build_and_cleanup() {
        let launch = serde_json::json!({"configurations":[{"name":"app","request":"launch","type":"native",
            "program":"/bin/echo","args":["main"],"preLaunchTask":"suite","postDebugTask":"cleanup"}]});
        let mut tasks = serde_json::json!({"tasks":[
            {"label":"suite","dependsOn":["build","check"],"dependsOrder":"sequence"},
            {"label":"build","command":"echo build"},
            {"label":"cleanup","command":"echo cleanup"},
            {"label":"check","command":"echo check"}
        ]});
        let out = execute(launch.clone(), tasks.clone(), 0);
        assert!(out.status.success());
        assert_eq!(out.stdout, b"build\ncheck\nmain\ncleanup\n");
        tasks["tasks"][1]["command"] = "exit 9".into();
        let out = execute(launch.clone(), tasks.clone(), 0);
        assert_eq!(out.status.code(), Some(9));
        assert!(out.stdout.is_empty());
        tasks["tasks"][1]["dependsOn"] = "suite".into();
        let mut c = Catalog::default();
        c.add("launch.json", &launch).unwrap();
        c.add("tasks.json", &tasks).unwrap();
        assert!(c
            .plan(1)
            .unwrap_err()
            .to_string()
            .contains("任务:suite → 任务:build → 任务:suite"));
    }
    #[test]
    fn depends_on_resolves_only_task_labels() {
        let tasks = serde_json::json!({"tasks":[{"label":"suite","dependsOn":"launch:app"},
            {"label":"launch:app","command":"echo task"},{"label":"bad","dependsOn":"launch:missing"}]});
        assert_eq!(execute(Value::Null, tasks.clone(), 0).stdout, b"task\n");
        let mut c = Catalog::default();
        c.add("tasks.json", &tasks).unwrap();
        c.add("launch.json",&serde_json::json!({"configurations":[{"name":"missing","type":"native","request":"launch","program":"/bin/true"}]})).unwrap();
        assert!(c.plan(2).is_err());
    }
}
