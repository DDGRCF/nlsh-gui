//! Only validate the display format of model-generated titles.
pub(crate) fn clean_title(text: &str) -> String {
    let text = text.trim();
    if text.chars().count() > 16
        || !text.chars().any(|c| ('一'..='鿿').contains(&c))
        || text.chars().any(char::is_control)
        || text.to_ascii_lowercase().starts_with("agent:")
    {
        // 不用模板回显或截断的标题覆盖终端原生标题。
        return String::new();
    }
    text.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_echo_and_truncation() {
        assert_eq!(clean_title("agent shell "), "");
        assert_eq!(clean_title("Agent: 任务"), "");
        assert_eq!(clean_title("测试标题\n其他"), "");
        assert_eq!(clean_title("正在尝试检查并连接本地开发服务器端口8080"), "");
        assert_eq!(clean_title("连接端口8080"), "连接端口8080");
    }
}
