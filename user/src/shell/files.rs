//! easy-fs currently has a single directory and 27-byte names.
use alloc::format;
use user_lib::{OpenFlags, close, file_size, inspect_abi as abi, open, read, snapshot, write};

pub fn valid(name: &str) -> bool {
    (1..=27).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub fn list() {
    let Ok(dir) = snapshot(abi::FILES) else {
        println!("目录快照读取失败或过大");
        return;
    };
    let count = dir.lines().count();
    println!(
        "easy-fs   /   {} 个文件   |   stat 文件名  查看字节数",
        count
    );
    let cols = if dir.lines().any(|s| s.len() >= 25) {
        2
    } else {
        3
    };
    for (i, file) in dir.lines().enumerate() {
        print!("{:<width$}", file, width = 75 / cols);
        if (i + 1) % cols == 0 || i + 1 == count {
            println!("");
        }
    }
}

pub fn command(cmd: &str, args: &str) {
    let (name, text) = super::split(args);
    let needs_text = cmd == "write";
    if !valid(name) || (needs_text && text.is_empty()) || (!needs_text && !text.is_empty()) {
        super::help(cmd);
        return;
    }
    let path = format!("{}\0", name);
    if cmd == "write" {
        if !name.ends_with(".txt") || name.len() <= 4 {
            println!("仅允许写入 .txt 文件，例如 write note.txt hello");
            return;
        }
        let fd = open(
            &path,
            OpenFlags::CREATE | OpenFlags::WRONLY | OpenFlags::TRUNC,
        );
        if fd < 0 {
            println!("无法写入 {}", name);
            return;
        }
        let n = write(fd as usize, text.as_bytes());
        close(fd as usize);
        if n == text.len() as isize {
            println!("{}    {} bytes written", name, n);
        } else {
            println!("写入不完整，请检查文件");
        }
        return;
    }
    let size = file_size(&path);
    if size < 0 {
        println!("找不到文件 {}", name);
        return;
    }
    if cmd == "stat" {
        println!("{}    {} bytes    easy-fs /", name, size);
        return;
    }
    let fd = open(&path, OpenFlags::RDONLY);
    if fd < 0 {
        println!("无法读取 {}", name);
        return;
    }
    let mut buf = [0; 512];
    let n = read(fd as usize, &mut buf);
    close(fd as usize);
    if n < 0 {
        println!("读取失败");
        return;
    }
    let bytes = &buf[..n as usize];
    if bytes.iter().any(|&b| !matches!(b, 9 | 10 | 13 | 32..=126)) {
        println!("跳过二进制或非 ASCII 文件，请使用 stat {}", name);
        return;
    }
    println!("{}", core::str::from_utf8(bytes).unwrap());
    if n < size {
        println!("仅显示前 512 字节");
    }
}
