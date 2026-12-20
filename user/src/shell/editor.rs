//! A small serial line editor. One ASCII byte per cell. Keep redraws within
//! a single 80-column terminal row, even at the 128-byte input limit.
use alloc::{string::String, vec::Vec};
use user_lib::console::getchar;
use user_lib::{inspect_abi as abi, snapshot};

const PROMPT: &str = "kp[/] >> ";
const MAX: usize = 128;
const VIEW: usize = 66;
const HISTORY: usize = 12;

fn redraw(line: &str, pos: usize) {
    let first = pos.saturating_sub(VIEW);
    let last = (first + VIEW).min(line.len());
    print!(
        "\r\x1b[2K{}{}{}",
        PROMPT,
        if first > 0 { "<" } else { "" },
        &line[first..last]
    );
    if last > pos {
        print!("\x1b[{}D", last - pos);
    }
}

fn complete(line: &mut String) {
    let (start, options): (usize, Vec<&str>);
    let directory;
    if let Some((cmd, arg)) = line.split_once(' ') {
        if arg.contains(' ') {
            return;
        }
        start = cmd.len() + 1;
        options = match cmd {
            "gateway" => alloc::vec!["normal", "burst"],
            "test" => alloc::vec!["base", "wait"],
            "help" => super::COMMANDS.iter().map(|c| c.0).collect(),
            "run" | "time" | "cat" | "stat" | "write" => {
                let Ok(files) = snapshot(abi::FILES) else {
                    return;
                };
                directory = files;
                directory
                    .lines()
                    .filter(|name| name.is_ascii() && !name.contains('\\'))
                    .collect()
            }
            _ => return,
        };
    } else {
        start = 0;
        options = super::COMMANDS.iter().map(|c| c.0).collect();
    }
    let mut hits = options.iter().filter(|s| s.starts_with(&line[start..]));
    let Some(first) = hits.next() else {
        print!("\x07");
        return;
    };
    if hits.next().is_some() {
        println!("");
        for opt in options.iter().filter(|s| s.starts_with(&line[start..])) {
            print!("{}  ", opt);
        }
        println!("");
    } else if start + first.len() < MAX {
        line.truncate(start);
        line.push_str(first);
        line.push(' ');
    }
}

fn escape() -> u8 {
    if !matches!(getchar(), b'[' | b'O') {
        return 0;
    }
    let key = getchar();
    if key.is_ascii_digit() {
        let mut end = getchar();
        while end.is_ascii_digit() || end == b';' {
            end = getchar();
        }
        if end != b'~' {
            return 0;
        }
    }
    key
}

pub fn read_line(history: &mut Vec<String>) -> String {
    let mut line = String::new();
    let mut draft = String::new();
    let mut index = history.len();
    let mut pos = 0;
    let mut invalid = false;
    print!("{}", PROMPT);
    loop {
        let key = getchar();
        if invalid && !matches!(key, 3 | 21 | b'\r' | b'\n') {
            continue;
        }
        match key {
            b'\r' | b'\n' => {
                println!("");
                if invalid {
                    println!("本行已取消。请输入最多 128 个 ASCII 字符。");
                    return String::new();
                }
                let text = line.trim();
                if !text.is_empty() && history.last().map(String::as_str) != Some(text) {
                    if history.len() == HISTORY {
                        history.remove(0);
                    }
                    history.push(String::from(text));
                }
                return line;
            }
            3 => {
                println!("^C");
                return String::new();
            }
            21 => {
                line.clear();
                pos = 0;
                invalid = false;
            }
            12 => print!("\x1b[2J\x1b[H"),
            8 | 127 if pos > 0 => {
                pos -= 1;
                line.remove(pos);
            }
            b'\t' if pos == line.len() => {
                complete(&mut line);
                pos = line.len();
            }
            27 => match escape() {
                b'A' if index > 0 => {
                    if index == history.len() {
                        draft.clone_from(&line);
                    }
                    index -= 1;
                    line.clone_from(&history[index]);
                    pos = line.len();
                }
                b'B' if index < history.len() => {
                    index += 1;
                    line.clone_from(history.get(index).unwrap_or(&draft));
                    pos = line.len();
                }
                b'C' if pos < line.len() => pos += 1,
                b'D' if pos > 0 => pos -= 1,
                b'H' | b'1' => pos = 0,
                b'F' | b'4' => pos = line.len(),
                b'3' if pos < line.len() => {
                    line.remove(pos);
                }
                _ => continue,
            },
            b' '..=b'~' if line.len() < MAX => {
                line.insert(pos, key as char);
                pos += 1;
                if pos == line.len() && pos <= VIEW {
                    print!("{}", key as char);
                    continue;
                }
            }
            127 => continue,
            32..=255 => {
                invalid = true;
                print!("\x07");
                continue;
            }
            _ => continue,
        }
        redraw(&line, pos);
    }
}
