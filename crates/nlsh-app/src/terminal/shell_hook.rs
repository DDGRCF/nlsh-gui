use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OscEvent {
    CwdChanged(String),
    PromptStart,
    CmdStart,
    CmdFinished(Option<i32>),
    Title(String),
}

enum ParseState {
    Normal,
    Esc,
    OscCollect(Vec<u8>),
    OscEsc(Vec<u8>),
}

/// 流式旁路 OSC 7 / OSC 133 / OSC 0|2 提取器（不吞原始终端显示字节，仅旁路触发事件）
pub struct OscStreamParser {
    state: ParseState,
}

impl Default for OscStreamParser {
    fn default() -> Self {
        Self::new()
    }
}

impl OscStreamParser {
    pub fn new() -> Self {
        Self {
            state: ParseState::Normal,
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Vec<OscEvent> {
        let mut events = Vec::new();
        for &b in bytes {
            let next = match std::mem::replace(&mut self.state, ParseState::Normal) {
                ParseState::Normal => {
                    if b == 0x1b {
                        ParseState::Esc
                    } else {
                        ParseState::Normal
                    }
                }
                ParseState::Esc => {
                    if b == b']' {
                        ParseState::OscCollect(Vec::with_capacity(64))
                    } else {
                        ParseState::Normal
                    }
                }
                ParseState::OscCollect(mut buf) => {
                    if b == 0x07 {
                        if let Some(ev) = parse_osc_payload(&buf) {
                            events.push(ev);
                        }
                        ParseState::Normal
                    } else if b == 0x1b {
                        ParseState::OscEsc(buf)
                    } else {
                        if buf.len() < 1024 {
                            buf.push(b);
                        }
                        ParseState::OscCollect(buf)
                    }
                }
                ParseState::OscEsc(buf) => {
                    if b == b'\\' {
                        if let Some(ev) = parse_osc_payload(&buf) {
                            events.push(ev);
                        }
                        ParseState::Normal
                    } else {
                        ParseState::Normal
                    }
                }
            };
            self.state = next;
        }
        events
    }
}

fn parse_osc_payload(buf: &[u8]) -> Option<OscEvent> {
    let text = std::str::from_utf8(buf).ok()?;
    let (code, rest) = text.split_once(';')?;
    match code {
        "7" => {
            // file://hostname/path/to/dir
            let path = if let Some(after_scheme) = rest.strip_prefix("file://") {
                if let Some(slash) = after_scheme.find('/') {
                    percent_decode(&after_scheme[slash..])
                } else {
                    return None;
                }
            } else {
                rest.to_string()
            };
            if path.is_empty() {
                None
            } else {
                Some(OscEvent::CwdChanged(path))
            }
        }
        "133" => {
            let mut parts = rest.split(';');
            match parts.next()? {
                "A" => Some(OscEvent::PromptStart),
                "C" => Some(OscEvent::CmdStart),
                "D" => {
                    let exit = parts.next().and_then(|s| s.parse::<i32>().ok());
                    Some(OscEvent::CmdFinished(exit))
                }
                _ => None,
            }
        }
        "0" | "2" => Some(OscEvent::Title(rest.to_string())),
        _ => None,
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub struct HookRcGuard {
    pub path: PathBuf,
}

impl HookRcGuard {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for HookRcGuard {
    fn drop(&mut self) {
        if self.path.is_dir() {
            let _ = std::fs::remove_dir_all(&self.path);
        } else {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

// Install shell-local functions only for ordinary binaries. User aliases
// and functions have priority. "command pi" etc. bypass the relay.
const MANUAL: &str = r#"
if [ -n "${NLSH_NATIVE_BIN:-}" ] && [ -x "$NLSH_NATIVE_BIN" ]; then
    for __nlsh_agent in codex claude pi opencode; do
        if [ -n "${ZSH_VERSION:-}" ]; then
            case "$(whence -w "$__nlsh_agent")" in
                *": command"|*": hashed") ;;
                *) continue ;;
            esac
        else
            [ "$(type -t "$__nlsh_agent")" = file ] || continue
        fi
        case "$__nlsh_agent" in
            codex)    function codex    { command "$NLSH_NATIVE_BIN" --native-run codex "$@"; } ;;
            claude)   function claude   { command "$NLSH_NATIVE_BIN" --native-run claude "$@"; } ;;
            pi)       function pi       { command "$NLSH_NATIVE_BIN" --native-run pi "$@"; } ;;
            opencode) function opencode { command "$NLSH_NATIVE_BIN" --native-run opencode "$@"; } ;;
        esac
    done
    unset __nlsh_agent
fi
"#;

/// 生成非侵入式 Zsh ZDOTDIR Hook 目录（保留用户原 ZDOTDIR/Oh My Zsh/Starship，附加 OSC 7 与 OSC 133 上报）
pub fn create_zsh_hook_dir() -> Option<HookRcGuard> {
    let dir = std::env::temp_dir().join(format!("nlsh-gui-zdot-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).ok()?;

    for name in [".zshenv", ".zprofile", ".zlogin"] {
        let forward = format!(
            "if [[ \"${{__NLSH_HAD_ZDOTDIR:-0}}\" = \"1\" ]]; then\n  [[ -f \"${{__NLSH_ORIG_ZDOTDIR}}/{name}\" ]] && source \"${{__NLSH_ORIG_ZDOTDIR}}/{name}\"\nelse\n  [[ -f \"${{HOME}}/{name}\" ]] && source \"${{HOME}}/{name}\"\nfi\n"
        );
        if std::fs::write(dir.join(name), forward).is_err() {
            let _ = std::fs::remove_dir_all(&dir);
            return None;
        }
    }

    let zshrc = r#"if [[ "${__NLSH_HAD_ZDOTDIR:-0}" = "1" ]]; then
  export ZDOTDIR="${__NLSH_ORIG_ZDOTDIR}"
else
  unset ZDOTDIR
fi
__nlsh_user_zdot="${ZDOTDIR:-$HOME}"
unset __NLSH_ORIG_ZDOTDIR __NLSH_HAD_ZDOTDIR
[[ -f "${__nlsh_user_zdot}/.zshrc" ]] && source "${__nlsh_user_zdot}/.zshrc"
unset __nlsh_user_zdot

__nlsh_in_cmd=0
__nlsh_osc7() {
  printf '\033]7;file://%s%s\007' "${HOST:-localhost}" "$PWD"
}
__nlsh_preexec() {
  __nlsh_in_cmd=1
  printf '\033]133;C\007'
}
__nlsh_precmd() {
  local rc=$?
  if [[ "$__nlsh_in_cmd" -eq 1 ]]; then
    printf '\033]133;D;%d\007' "$rc"
    __nlsh_in_cmd=0
  fi
  __nlsh_osc7
  printf '\033]133;A\007'
}
autoload -Uz add-zsh-hook
add-zsh-hook chpwd __nlsh_osc7
add-zsh-hook preexec __nlsh_preexec
add-zsh-hook precmd __nlsh_precmd
"#;
    if std::fs::write(dir.join(".zshrc"), [zshrc, MANUAL].concat()).is_err() {
        let _ = std::fs::remove_dir_all(&dir);
        return None;
    }
    Some(HookRcGuard { path: dir })
}

/// 生成非侵入式 Bash Hook rcfile（保留用户 ~/.bashrc，安全附加 OSC 7 与 OSC 133 上报）
pub fn create_hook_rcfile() -> Option<HookRcGuard> {
    let path = std::env::temp_dir().join(format!("nlsh-gui-rc-{}.bash", Uuid::new_v4()));
    let script = r#"
[ -f "$HOME/.bashrc" ] && source "$HOME/.bashrc"
# PS0 is expanded once after reading a command, before execution. A DEBUG
# trap would also count prompt plugins and overwrite the user's own trap.
PS0=$'\033]133;C\007'${PS0-}
__nlsh_precmd() {
    local rc=$?
    printf '\033]133;D;%d\007' "$rc"
    printf '\033]7;file://%s%s\007' "${HOSTNAME:-localhost}" "$PWD"
    printf '\033]133;A\007'
    return "$rc"
}
if (( BASH_VERSINFO[0] > 5 || (BASH_VERSINFO[0] == 5 && BASH_VERSINFO[1] >= 1) )); then
    PROMPT_COMMAND=(__nlsh_precmd "${PROMPT_COMMAND[@]}")
else
    PROMPT_COMMAND="__nlsh_precmd${PROMPT_COMMAND:+; $PROMPT_COMMAND}"
fi
"#;
    std::fs::write(&path, [script, MANUAL].concat()).ok()?;
    Some(HookRcGuard { path })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osc_stream_parser_extracts_cwd_and_cmd_lifecycle() {
        let mut p = OscStreamParser::new();
        let data = b"hello\x1b]7;file://fedora/home/r/Scripts%20Test\x07\x1b]133;A\x07\x1b]133;C\x07output\x1b]133;D;2\x1b\\";
        let evs = p.feed(data);
        assert_eq!(
            evs,
            vec![
                OscEvent::CwdChanged("/home/r/Scripts Test".into()),
                OscEvent::PromptStart,
                OscEvent::CmdStart,
                OscEvent::CmdFinished(Some(2)),
            ]
        );
    }

    #[test]
    fn create_zsh_hook_dir_creates_and_cleans_up_files() {
        let guard = create_zsh_hook_dir().expect("创建 zsh hook 目录");
        let dir = guard.path().to_path_buf();
        assert!(dir.is_dir());
        assert!(dir.join(".zshenv").is_file());
        assert!(dir.join(".zshrc").is_file());
        let zshrc = std::fs::read_to_string(dir.join(".zshrc")).unwrap();
        assert!(zshrc.contains("add-zsh-hook"));
        drop(guard);
        assert!(!dir.exists());
    }
}
