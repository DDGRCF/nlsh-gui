//! PRIMARY is the last mouse selection. CLIPBOARD changes only on explicit copy.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Selection {
    Clipboard,
    Primary,
}
use Selection::*;

pub(super) enum Request {
    Copy(Selection, String),
    Paste(Selection, FocusTarget),
}

fn commands(selection: Selection, write: bool, wayland: bool, x11: bool) -> Vec<Command> {
    let mut list = Vec::new();
    let primary = selection == Primary;
    if wayland {
        let mut cmd = Command::new(if write { "wl-copy" } else { "wl-paste" });
        if primary {
            cmd.arg("--primary");
        }
        if write {
            cmd.args(["--type", "text/plain;charset=utf-8"]);
        } else {
            cmd.args(["--no-newline", "--type", "text"]);
        }
        list.push(cmd);
    }
    if x11 {
        let mut clip = Command::new("xclip");
        clip.args([
            "-selection",
            if primary { "primary" } else { "clipboard" },
            if write { "-in" } else { "-out" },
        ]);
        list.push(clip);
        let mut sel = Command::new("xsel");
        sel.args([
            if primary { "--primary" } else { "--clipboard" },
            if write { "--input" } else { "--output" },
        ]);
        list.push(sel);
    }
    list
}

fn tools(selection: Selection, write: bool) -> Vec<Command> {
    let has = |key| std::env::var_os(key).is_some_and(|v| !v.is_empty());
    commands(
        selection,
        write,
        has("WAYLAND_DISPLAY") || has("WAYLAND_SOCKET"),
        has("DISPLAY"),
    )
}

fn write(selection: Selection, text: &str) -> bool {
    tools(selection, true).into_iter().any(|mut cmd| {
        let Ok(mut child) = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            return false;
        };
        let sent = child
            .stdin
            .take()
            .is_some_and(|mut stdin| stdin.write_all(text.as_bytes()).is_ok());
        child.wait().is_ok_and(|s| s.success()) && sent
    })
}

fn read(selection: Selection) -> Option<String> {
    tools(selection, false).into_iter().find_map(|mut cmd| {
        let out = cmd.output().ok()?;
        if !out.status.success() {
            return None;
        }
        String::from_utf8(out.stdout).ok()
    })
}

pub(super) fn clipboard_paste() -> Option<String> {
    read(Clipboard)
}

// Serialize ownership changes and reads so a quick middle click sees the new selection.
pub(super) fn worker(
    tx: mpsc::Sender<AsyncResult>,
    wake: Arc<dyn Fn() + Send + Sync>,
) -> mpsc::SyncSender<Request> {
    let (send, receive) = mpsc::sync_channel(16);
    std::thread::spawn(move || {
        for request in receive {
            let result = match request {
                Request::Copy(selection, text) => {
                    let ok = write(selection, &text);
                    if selection == Primary {
                        continue;
                    }
                    AsyncResult::Copied(ok)
                }
                Request::Paste(selection, target) => AsyncResult::Paste(target, read(selection)),
            };
            if tx.send(result).is_err() {
                break;
            }
            wake();
        }
    });
    send
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backend_order_and_selections_are_independent() {
        for write in [true, false] {
            for (selection, name) in [(Primary, "primary"), (Clipboard, "clipboard")] {
                let list = commands(selection, write, true, true);
                assert_eq!(
                    list[0].get_program(),
                    if write { "wl-copy" } else { "wl-paste" }
                );
                assert_eq!(
                    list[0].get_args().any(|a| a == "--primary"),
                    selection == Primary
                );
                assert_eq!(list[1].get_program(), "xclip");
                assert_eq!(list[1].get_args().nth(1).unwrap(), name);
                assert_eq!(list[2].get_program(), "xsel");
                assert_eq!(
                    list[2].get_args().next().unwrap().to_str().unwrap(),
                    format!("--{name}")
                );
                assert_eq!(
                    commands(selection, write, false, true)[0].get_program(),
                    "xclip"
                );
                assert_eq!(commands(selection, write, true, false).len(), 1);
            }
        }
    }
}
