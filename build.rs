use std::{env, fs, path::PathBuf};

use base64::{Engine, engine::general_purpose};

fn main() {
    println!("cargo:rerun-if-changed=.env");
    println!("cargo:rerun-if-changed=packaging/windows.rc");
    println!("cargo:rerun-if-changed=packaging/netease-music-gpui.ico");
    println!("cargo:rerun-if-changed=Cargo.toml");
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("Cargo manifest directory"));
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"));
    embed_official_credentials(&root, &output);
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let output = output.join("windows.rc");
    let version_numbers = ["MAJOR", "MINOR", "PATCH"]
        .map(|part| env::var(format!("CARGO_PKG_VERSION_{part}")).unwrap())
        .join(",");
    let resource = include_str!("packaging/windows.rc")
        .replace("@VERSION_NUMBERS@", &format!("{version_numbers},0"))
        .replace("@VERSION@", &env::var("CARGO_PKG_VERSION").unwrap())
        .replace(
            "@ICON_PATH@",
            &root
                .join("packaging/netease-music-gpui.ico")
                .to_string_lossy()
                .replace('\\', "/"),
        );
    fs::write(&output, resource).expect("write Windows application resources");
    // GPUI 按资源 ID 1 加载窗口图标；同一个图标也供资源管理器读取。
    embed_resource::compile_for(&output, ["netease-music-gpui"], embed_resource::NONE)
        .manifest_required()
        .expect("compile Windows application icon and version information");
}

fn embed_official_credentials(root: &std::path::Path, output: &std::path::Path) {
    let source = match fs::read_to_string(root.join(".env")) {
        Ok(source) => source,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => panic!("read local .env: {error}"),
    };
    let mut app_id = "";
    let mut private_key = "";
    for line in source.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        let target = match name.trim() {
            "NETEASE_APP_ID" => &mut app_id,
            "NETEASE_PRIVATE_KEY" => &mut private_key,
            _ => continue,
        };
        // 开放平台的复制按钮返回单行值。保留 Base64 末尾的等号。
        let value = value.split('#').next().unwrap_or_default().trim();
        *target = value.trim_matches(['\'', '"']);
    }
    let credentials = if app_id.is_empty() || private_key.is_empty() {
        "None".to_owned()
    } else if !complete_private_key(private_key) {
        println!(
            "cargo:warning=.env 的 NETEASE_PRIVATE_KEY 不是完整的 Base64 私钥，请从开放平台使用复制按钮获取完整值"
        );
        "None".to_owned()
    } else {
        format!("Some(({app_id:?}, {private_key:?}))")
    };
    // 通过生成文件编译进程序，避免把值写入 Cargo 的构建指令和日志。
    let mut file = fs::OpenOptions::new();
    file.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        file.mode(0o600);
    }
    use std::io::Write;
    file.open(output.join("official_credentials.rs"))
        .and_then(|mut file| file.write_all(credentials.as_bytes()))
        .expect("write compiled official CLI credentials");
}

fn complete_private_key(key: &str) -> bool {
    let Ok(der) = general_purpose::STANDARD
        .decode(key)
        .or_else(|_| general_purpose::STANDARD_NO_PAD.decode(key))
    else {
        return false;
    };
    match der.as_slice() {
        [0x30, length @ 1..=127, body @ ..] => body.len() == usize::from(*length),
        [0x30, header @ 0x81..=0x84, rest @ ..] => {
            let Some((length, body)) = rest.split_at_checked(usize::from(*header & 0x7f)) else {
                return false;
            };
            let length = length
                .iter()
                .fold(0usize, |length, byte| (length << 8) | usize::from(*byte));
            length > 0 && body.len() == length
        }
        _ => false,
    }
}
