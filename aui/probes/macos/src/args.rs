
pub const HELP: &str = "用法：./build/aui-probe <命令>
  check                                   看当前授权，不弹窗
  request                                 让系统弹出授权询问
  v1 [--other-space]                      弹窗与窗口状态的画面
  v2 --grant none|ask|always|full [--locked] [--no-events]
                                          当前授权下各操作能不能用（--grant 只是标签）
  v3                                      后台点击与写入是否真的生效
  inspect --bundle <ID>                   列出某应用的控件名，只显示在屏幕上
  app --bundle <ID> --label <名字> [--role <角色>] (--press | --value <文字>)
                                          对你点名的一个控件做一次操作
通用选项：
  --only appkit,swiftui,electron          只测这些测试窗口
  --via app|cli                           由 AuiProbe.app（默认）或命令行程序自己来测
  --note <文字>                           记一句备注到结果里
  --include-text                          仅 app：允许把控件名和内容写进结果文件";

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Args {
    pub cmd: String,
    pub grant: Option<String>,
    pub only: Vec<String>,
    pub via: String,
    pub note: Option<String>,
    pub bundle: Option<String>,
    pub label: Option<String>,
    pub role: Option<String>,
    pub value: Option<String>,
    pub press: bool,
    pub include_text: bool,
    pub other_space: bool,
    pub locked: bool,
    pub no_events: bool,
    pub driver: bool,
    pub log: Option<String>,
    pub parent: i32,
    pub context: Option<String>,
    pub raw: Vec<String>,
}

pub fn parse(v: Vec<String>) -> Result<Args, String> {
    let mut a = Args {
        via: "app".into(),
        raw: v.clone(),
        ..Args::default()
    };
    let mut it = v.into_iter();
    while let Some(x) = it.next() {
        let mut next = |n: &str| it.next().ok_or(format!("{n} 后面缺一个值"));
        match x.as_str() {
            "--grant" => a.grant = Some(next(&x)?),
            "--only" => a.only = next(&x)?.split(',').map(|s| s.trim().to_string()).collect(),
            "--via" => a.via = next(&x)?,
            "--note" => a.note = Some(next(&x)?),
            "--bundle" => a.bundle = Some(next(&x)?),
            "--label" => a.label = Some(next(&x)?),
            "--role" => a.role = Some(next(&x)?),
            "--value" => a.value = Some(next(&x)?),
            "--press" => a.press = true,
            "--include-text" => a.include_text = true,
            "--other-space" => a.other_space = true,
            "--locked" => a.locked = true,
            "--no-events" => a.no_events = true,
            "--driver" => a.driver = true,
            "--log" => a.log = Some(next(&x)?),
            "--parent" => a.parent = next(&x)?.parse().map_err(|_| "--parent".to_string())?,
            "--context" => a.context = Some(next(&x)?),
            _ if a.cmd.is_empty() && !x.starts_with('-') => a.cmd = x,
            _ => return Err(format!("不认识的参数：{x}")),
        }
    }
    let need = |ok: bool, m: &str| if ok { Ok(()) } else { Err(m.to_string()) };
    need(
        ["app", "cli"].contains(&a.via.as_str()),
        "--via 只能是 app 或 cli",
    )?;
    need(
        a.only
            .iter()
            .all(|o| ["appkit", "swiftui", "electron"].contains(&o.as_str())),
        "--only 只能是 appkit、swiftui、electron",
    )?;
    match a.cmd.as_str() {
        "check" | "request" | "v1" | "v3" => {}
        "v2" => need(
            a.grant
                .as_deref()
                .is_some_and(|g| ["none", "ask", "always", "full"].contains(&g)),
            "v2 需要 --grant none、ask、always 或 full",
        )?,
        "inspect" => need(a.bundle.is_some(), "inspect 需要 --bundle")?,
        "app" => need(
            a.bundle.is_some() && a.label.is_some() && (a.press != a.value.is_some()),
            "app 需要 --bundle、--label，以及 --press 或 --value 其中一个",
        )?,
        "" => return Err("请给一个命令".into()),
        c => return Err(format!("不认识的命令：{c}")),
    }
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(s: &[&str]) -> Result<Args, String> {
        parse(s.iter().map(|s| s.to_string()).collect())
    }
    #[test]
    fn guards() {
        assert!(p(&[]).is_err());
        assert!(p(&["v2"]).is_err());
        assert!(p(&["v2", "--grant", "maybe"]).is_err());
        assert!(p(&["v1", "--only", "safari"]).is_err());
        assert!(p(&["app", "--bundle", "x", "--label", "y"]).is_err());
        assert!(p(&["app", "--bundle", "x", "--label", "y", "--press", "--value", "z"]).is_err());
        assert!(p(&["app", "--bundle", "x", "--value", "z"]).is_err());
        assert!(p(&["v1", "--typo"]).is_err());
    }
    #[test]
    fn good() {
        let a = p(&[
            "v2",
            "--grant",
            "ask",
            "--only",
            "appkit, electron",
            "--via",
            "cli",
        ])
        .unwrap();
        assert_eq!((a.via.as_str(), a.only.len()), ("cli", 2));
        let a = p(&["app", "--bundle", "x", "--label", "标题", "--value", "你好"]).unwrap();
        assert_eq!(a.value.as_deref(), Some("你好"));
        let mut again = vec!["--driver".to_string()];
        again.extend(a.raw.clone());
        assert!(parse(again).unwrap().driver);
    }
}
