//! docker run 转 docker-compose：解析命令行参数，生成合法的 YAML 片段。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{copy_button, error, note, stat};
use crate::theme::{Tokens, font_px};

/// 解析结果：compose 服务定义所需的最小信息。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunSpec {
    pub image: String,
    pub name: Option<String>,
    pub ports: Vec<String>,
    pub volumes: Vec<String>,
    pub env: Vec<String>,
    pub restart: Option<String>,
    pub network: Option<String>,
    pub workdir: Option<String>,
    pub user: Option<String>,
    pub entrypoint: Option<String>,
    pub command: Vec<String>,
    /// 被忽略的开关，用于给用户解释。
    pub ignored: Vec<String>,
}

/// 把一段 shell 风格的文本切成参数：支持单引号、双引号、反斜杠转义与行尾续行。
pub fn split_args(input: &str) -> Result<Vec<String>, String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut has_token = false;
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\'' => {
                has_token = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => current.push(c),
                        None => return Err("单引号没有闭合".to_string()),
                    }
                }
            }
            '"' => {
                has_token = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            // 双引号内同样支持反斜杠续行。
                            Some('\n') => {}
                            Some('\r') if chars.peek() == Some(&'\n') => {
                                chars.next();
                            }
                            Some(c @ ('"' | '\\' | '$' | '`')) => current.push(c),
                            Some(c) => {
                                current.push('\\');
                                current.push(c);
                            }
                            None => return Err("反斜杠后面缺少字符".to_string()),
                        },
                        Some(c) => current.push(c),
                        None => return Err("双引号没有闭合".to_string()),
                    }
                }
            }
            '\\' => match chars.next() {
                // 行尾反斜杠是 shell 续行符，直接丢弃（兼容 CRLF）。
                Some('\n') => {}
                Some('\r') if chars.peek() == Some(&'\n') => {
                    chars.next();
                }
                Some(c) => {
                    has_token = true;
                    current.push(c);
                }
                None => return Err("反斜杠后面缺少字符".to_string()),
            },
            c if c.is_whitespace() => {
                if has_token {
                    args.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            c => {
                has_token = true;
                current.push(c);
            }
        }
    }
    if has_token {
        args.push(current);
    }
    Ok(args)
}

/// 需要忽略的运行期开关：它们只影响本地终端，不写进 compose。
const IGNORED_FLAGS: [&str; 6] = ["-d", "--detach", "-i", "-t", "-it", "--interactive"];

/// 把 shell 的当前目录展开（`$(pwd)`、`${PWD}`、`$PWD`）改写为 compose 可识别的相对路径 `.`。
/// Compose 不会执行命令替换，`$(pwd)` 原样写进 YAML 会触发插值错误。
pub fn expand_pwd(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find('$') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        let consumed = if tail.starts_with("$(pwd)") || tail.starts_with("${PWD}") {
            6
        } else if tail.starts_with("$PWD")
            && !tail[4..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            4
        } else {
            out.push('$');
            rest = &tail[1..];
            continue;
        };
        out.push('.');
        rest = &tail[consumed..];
    }
    out.push_str(rest);
    out
}

/// 解析 docker run 参数。允许开头带 `docker run` 或 `docker container run`。
pub fn parse_run(input: &str) -> Result<RunSpec, String> {
    let mut args = split_args(input)?;
    if args.is_empty() {
        return Err("请输入 docker run 命令".to_string());
    }
    // 去掉命令前缀。
    if args.first().is_some_and(|a| a == "docker" || a == "sudo") {
        args.remove(0);
        if args.first().is_some_and(|a| a == "container") {
            args.remove(0);
        }
        if args.first().is_some_and(|a| a == "run") {
            args.remove(0);
        } else {
            return Err("命令里没有 run 子命令".to_string());
        }
    } else if args.first().is_some_and(|a| a == "run") {
        args.remove(0);
    }

    let mut spec = RunSpec::default();
    let mut index = 0usize;
    while index < args.len() {
        let arg = args[index].clone();
        if !arg.starts_with('-') || arg == "-" {
            // 第一个非选项就是镜像名，其后全部是容器内命令。
            spec.image = arg;
            spec.command = args[index + 1..].to_vec();
            break;
        }
        // --opt=value 形式先拆开。
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => {
                (flag.to_string(), Some(value.to_string()))
            }
            _ => (arg.clone(), None),
        };
        let take_value = |index: &mut usize| -> Result<String, String> {
            if let Some(value) = inline.clone() {
                return Ok(value);
            }
            *index += 1;
            args.get(*index)
                .cloned()
                .ok_or_else(|| format!("{flag} 缺少取值"))
        };
        match flag.as_str() {
            "--name" => spec.name = Some(take_value(&mut index)?),
            "-p" | "--publish" => spec.ports.push(take_value(&mut index)?),
            "-v" | "--volume" => {
                let value = take_value(&mut index)?;
                spec.volumes.push(expand_pwd(&value));
            }
            "-e" | "--env" => spec.env.push(take_value(&mut index)?),
            "--restart" => spec.restart = Some(take_value(&mut index)?),
            "--network" | "--net" => spec.network = Some(take_value(&mut index)?),
            "-w" | "--workdir" => spec.workdir = Some(expand_pwd(&take_value(&mut index)?)),
            "-u" | "--user" => spec.user = Some(take_value(&mut index)?),
            "--entrypoint" => spec.entrypoint = Some(take_value(&mut index)?),
            other if IGNORED_FLAGS.contains(&other) => {
                if !spec.ignored.iter().any(|f| f == other) {
                    spec.ignored.push(other.to_string());
                }
            }
            other => {
                return Err(format!(
                    "暂不支持的选项：{other}；可以先用支持的写法生成，再手工补充"
                ));
            }
        }
        index += 1;
    }
    if spec.image.is_empty() {
        return Err("没有找到镜像名，请在选项之后写上镜像，例如 nginx:alpine".to_string());
    }
    Ok(spec)
}

/// 需要加引号的 YAML 标量：含特殊字符或首字符敏感时统一用双引号。
pub fn yaml_scalar(text: &str) -> String {
    let needs_quote = text.is_empty()
        || text.chars().any(|c| {
            matches!(
                c,
                ':' | '#'
                    | '{'
                    | '}'
                    | '['
                    | ']'
                    | ','
                    | '&'
                    | '*'
                    | '?'
                    | '|'
                    | '-'
                    | '<'
                    | '>'
                    | '='
                    | '!'
                    | '%'
                    | '@'
                    | '`'
            )
        })
        || text.starts_with([' ', '\t', '\'', '"'])
        || text.ends_with(' ')
        || text.parse::<f64>().is_ok()
        || matches!(text, "true" | "false" | "null" | "yes" | "no");
    if needs_quote {
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        text.to_string()
    }
}

/// 生成 compose 的 YAML 文本（服务名默认取容器名或镜像名）。
pub fn to_compose(spec: &RunSpec) -> String {
    let service = spec.name.clone().unwrap_or_else(|| {
        spec.image
            .split([':', '/'])
            .next()
            .unwrap_or("app")
            .to_string()
    });
    let mut out = String::from("services:\n");
    out.push_str(&format!("  {}:\n", yaml_scalar(&service)));
    out.push_str(&format!("    image: {}\n", yaml_scalar(&spec.image)));
    if let Some(name) = &spec.name {
        out.push_str(&format!("    container_name: {}\n", yaml_scalar(name)));
    }
    if let Some(restart) = &spec.restart {
        out.push_str(&format!("    restart: {}\n", yaml_scalar(restart)));
    }
    if let Some(network) = &spec.network {
        out.push_str(&format!("    network_mode: {}\n", yaml_scalar(network)));
    }
    if let Some(user) = &spec.user {
        out.push_str(&format!("    user: {}\n", yaml_scalar(user)));
    }
    if let Some(workdir) = &spec.workdir {
        out.push_str(&format!("    working_dir: {}\n", yaml_scalar(workdir)));
    }
    if let Some(entrypoint) = &spec.entrypoint {
        out.push_str(&format!("    entrypoint: {}\n", yaml_scalar(entrypoint)));
    }
    if !spec.ports.is_empty() {
        out.push_str("    ports:\n");
        for port in &spec.ports {
            out.push_str(&format!("      - {}\n", yaml_scalar(port)));
        }
    }
    if !spec.volumes.is_empty() {
        out.push_str("    volumes:\n");
        for volume in &spec.volumes {
            out.push_str(&format!("      - {}\n", yaml_scalar(volume)));
        }
    }
    if !spec.env.is_empty() {
        out.push_str("    environment:\n");
        for item in &spec.env {
            out.push_str(&format!("      - {}\n", yaml_scalar(item)));
        }
    }
    if !spec.command.is_empty() {
        out.push_str("    command:\n");
        for item in &spec.command {
            out.push_str(&format!("      - {}\n", yaml_scalar(item)));
        }
    }
    out
}

/// 页面状态。
pub struct DockerComposePage {
    input: String,
    output: String,
    ignored: Vec<String>,
    error: String,
    copied: bool,
}

impl DockerComposePage {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            output: String::new(),
            ignored: Vec::new(),
            error: String::new(),
            copied: false,
        }
    }

    /// 重新解析并生成 YAML。
    pub fn run(&mut self) {
        self.copied = false;
        if self.input.trim().is_empty() {
            self.output.clear();
            self.ignored.clear();
            self.error.clear();
            return;
        }
        match parse_run(&self.input) {
            Ok(spec) => {
                self.output = to_compose(&spec);
                self.ignored = spec.ignored.clone();
                self.error.clear();
            }
            Err(message) => {
                self.output.clear();
                self.ignored.clear();
                self.error = message;
            }
        }
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                if ui.button("示例").ghost().small().clicked() {
                    self.input = SAMPLE.to_string();
                    self.run();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.input.clear();
                    self.output.clear();
                    self.ignored.clear();
                    self.error.clear();
                    ui.request_repaint();
                }
                ui.spacer();
                stat(
                    ui,
                    t,
                    "支持 image、--name、-p、-v、-e、--restart、--network、-w、-u、--entrypoint",
                );
            });

            ui.row().w_fill().h_fill().gap(12).children(|ui| {
                ui.column().w_fill().h_fill().gap(4).children(|ui| {
                    ui.text("docker run 命令")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    if ui
                        .text_input(&mut self.input)
                        .multiline(12)
                        .mono()
                        .w_fill()
                        .h_fill()
                        .placeholder("docker run -d -p 8080:80 --name web nginx:alpine")
                        .response()
                        .changed()
                    {
                        self.run();
                    }
                });

                ui.column().w_fill().h_fill().gap(4).children(|ui| {
                    ui.text("docker-compose.yml")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    ui.text_input(&mut self.output)
                        .multiline(12)
                        .mono()
                        .read_only()
                        .w_fill()
                        .h_fill()
                        .placeholder("生成的 YAML 会显示在这里");
                });
            });

            ui.row().w_fill().items_center().gap(10).children(|ui| {
                copy_button(ui, t, &self.output, &mut self.copied);
                ui.spacer();
                if !self.ignored.is_empty() {
                    stat(
                        ui,
                        t,
                        &format!(
                            "已忽略：{}（只影响终端附着，compose 里不需要）",
                            self.ignored.join(" ")
                        ),
                    );
                }
            });
            error(ui, t, &self.error);
            note(
                ui,
                t,
                "生成的是 v2+ 写法的 services 片段；遇到未支持的选项会直接报错，避免悄悄丢参数。",
            );
        });
    }
}

const SAMPLE: &str = "docker run -d -it --name web -p 8080:80 -p 127.0.0.1:8443:443 -v D:/data:/usr/share/nginx/html -e TZ=Asia/Shanghai --restart unless-stopped --network bridge nginx:alpine nginx -g 'daemon off;'";

impl Default for DockerComposePage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for DockerComposePage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(DockerComposePage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_quotes_and_escapes() {
        let args = split_args("run -e \"A=hello world\" -e 'B=x y' img --flag").unwrap();
        assert_eq!(args[0], "run");
        assert_eq!(args[2], "A=hello world");
        assert_eq!(args[4], "B=x y");
        assert!(split_args("a 'b").is_err());
        assert!(split_args("a \"b").is_err());
    }

    #[test]
    fn parses_full_command() {
        let spec = parse_run(SAMPLE).unwrap();
        assert_eq!(spec.image, "nginx:alpine");
        assert_eq!(spec.name.as_deref(), Some("web"));
        assert_eq!(spec.ports.len(), 2);
        assert_eq!(spec.restart.as_deref(), Some("unless-stopped"));
        assert_eq!(spec.command, vec!["nginx", "-g", "daemon off;"]);
        assert!(spec.ignored.contains(&"-d".to_string()));
        assert!(spec.ignored.contains(&"-it".to_string()));
    }

    #[test]
    fn compose_yaml_quotes_special_values() {
        let spec =
            parse_run("docker run -p 8080:80 -e 'A=x:y' -v 'C:\\\\data:/data' --name app img:1")
                .unwrap();
        let yaml = to_compose(&spec);
        assert!(yaml.starts_with("services:\n"));
        // 含冒号的标量必须加引号，否则 YAML 会把它当成映射。
        assert!(yaml.contains("image: \"img:1\""), "{yaml}");
        assert!(yaml.contains("\"8080:80\""));
        assert!(yaml.contains("\"A=x:y\""));
    }

    #[test]
    fn generated_yaml_parses_as_compose() {
        let spec = parse_run(SAMPLE).unwrap();
        let yaml = to_compose(&spec);
        let value: serde_yaml::Value = serde_yaml::from_str(&yaml).unwrap();
        let service = &value["services"]["web"];
        assert_eq!(service["image"].as_str(), Some("nginx:alpine"));
        assert_eq!(service["ports"].as_sequence().unwrap().len(), 2);
    }

    #[test]
    fn rejects_bad_commands() {
        assert!(parse_run("").is_err());
        assert!(parse_run("docker ps").is_err());
        assert!(parse_run("docker run -p").is_err());
        assert!(parse_run("docker run --unknown x nginx").is_err());
        assert!(parse_run("docker run -d").unwrap_err().contains("镜像"));
    }

    #[test]
    fn page_reports_error_and_keeps_output_clean() {
        let mut page = DockerComposePage::new();
        page.input = "docker run".to_string();
        page.run();
        assert!(page.output.is_empty());
        assert!(!page.error.is_empty());
        page.input = SAMPLE.to_string();
        page.run();
        assert!(page.error.is_empty());
        assert!(page.output.contains("container_name: web"));
    }

    /// 用户反馈的 komari 示例：带行尾续行与 $(pwd) 卷路径。
    const KOMARI: &str = r"docker run -d \
  -p 25774:25774 \
  -v $(pwd)/data:/app/data \
  --name komari \
  --restart unless-stopped \
  ghcr.io/komari-monitor/komari:latest";

    #[test]
    fn handles_line_continuations_and_pwd_volume() {
        let spec = parse_run(KOMARI).unwrap();
        assert_eq!(spec.image, "ghcr.io/komari-monitor/komari:latest");
        assert_eq!(spec.name.as_deref(), Some("komari"));
        assert_eq!(spec.ports, vec!["25774:25774"]);
        assert_eq!(spec.volumes, vec!["./data:/app/data"]);
        assert_eq!(spec.restart.as_deref(), Some("unless-stopped"));
        assert!(spec.command.is_empty());
        let yaml = to_compose(&spec);
        assert!(!yaml.contains("$(pwd)"), "{yaml}");
        let value: serde_yaml::Value = serde_yaml::from_str(&yaml).unwrap();
        let service = &value["services"]["komari"];
        assert_eq!(
            service["image"].as_str(),
            Some("ghcr.io/komari-monitor/komari:latest")
        );
        assert_eq!(service["container_name"].as_str(), Some("komari"));
        assert_eq!(service["restart"].as_str(), Some("unless-stopped"));
        assert_eq!(service["ports"][0].as_str(), Some("25774:25774"));
        assert_eq!(service["volumes"][0].as_str(), Some("./data:/app/data"));
    }

    #[test]
    fn handles_crlf_line_continuations() {
        let command = KOMARI.replace("\\\n", "\\\r\n");
        let spec = parse_run(&command).unwrap();
        assert_eq!(spec.image, "ghcr.io/komari-monitor/komari:latest");
        assert_eq!(spec.volumes, vec!["./data:/app/data"]);
    }

    #[test]
    fn joins_continued_lines_inside_and_outside_quotes() {
        let args = split_args(
            r#"run \
  -e "A=1 \
2" -e 'B=3 \
4' img"#,
        )
        .unwrap();
        assert_eq!(args, vec!["run", "-e", "A=1 2", "-e", "B=3 \\\n4", "img"]);
    }

    #[test]
    fn expands_pwd_forms_in_volumes_and_workdir() {
        assert_eq!(expand_pwd("$(pwd)/data:/app/data"), "./data:/app/data");
        assert_eq!(expand_pwd("${PWD}/data:/app/data"), "./data:/app/data");
        assert_eq!(expand_pwd("$PWD/data:/app/data"), "./data:/app/data");
        assert_eq!(expand_pwd("$(pwd):/app"), ".:/app");
        assert_eq!(expand_pwd("$PWDX:/data"), "$PWDX:/data");
        assert_eq!(expand_pwd("/host/data:/app/data"), "/host/data:/app/data");
        let spec = parse_run("docker run -v $(pwd)/data:/app/data -w ${PWD}/app img").unwrap();
        assert_eq!(spec.volumes, vec!["./data:/app/data"]);
        assert_eq!(spec.workdir.as_deref(), Some("./app"));
    }
}
