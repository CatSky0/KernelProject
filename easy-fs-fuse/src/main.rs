// Source: https://github.com/rcore-os/rCore-Tutorial-v3/blob/47bbec297476f0009b8b3ac99fc9fb11743bd837/easy-fs-fuse/src/main.rs (GPL-3.0).
use clap::{App, Arg};
use easy_fs::{block_cache_sync_all, BlockDevice, EasyFileSystem};
use std::fs::{read_dir, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::Arc;
use std::sync::Mutex;

const BLOCK_SZ: usize = 512;

struct BlockFile(Mutex<File>);

impl BlockDevice for BlockFile {
    fn read_block(&self, block_id: usize, buf: &mut [u8]) {
        let mut file = self.0.lock().unwrap();
        file.seek(SeekFrom::Start((block_id * BLOCK_SZ) as u64))
            .expect("Error when seeking!");
        assert_eq!(file.read(buf).unwrap(), BLOCK_SZ, "Not a complete block!");
    }

    fn write_block(&self, block_id: usize, buf: &[u8]) {
        let mut file = self.0.lock().unwrap();
        file.seek(SeekFrom::Start((block_id * BLOCK_SZ) as u64))
            .expect("Error when seeking!");
        assert_eq!(file.write(buf).unwrap(), BLOCK_SZ, "Not a complete block!");
    }
}

fn main() {
    easy_fs_pack().expect("Error when packing easy-fs!");
}

fn easy_fs_pack() -> std::io::Result<()> {
    let matches = App::new("EasyFileSystem packer")
        .arg(
            Arg::with_name("source")
                .short("s")
                .long("source")
                .takes_value(true)
                .help("Executable source dir(with backslash)"),
        )
        .arg(
            Arg::with_name("target")
                .short("t")
                .long("target")
                .takes_value(true)
                .help("Executable target dir(with backslash)"),
        )
        .arg(
            Arg::with_name("init")
                .long("init")
                .takes_value(true)
                .default_value("initproc"),
        )
        .arg(Arg::with_name("output").long("output").takes_value(true))
        .arg(Arg::with_name("blocks").long("blocks").takes_value(true).default_value("32768"))
        .get_matches();
    let src_path = matches.value_of("source").unwrap();
    let target_path = matches.value_of("target").unwrap();
    let init = matches.value_of("init").unwrap();
    let default_output = format!("{}fs.img", target_path);
    let output = matches.value_of("output").unwrap_or(&default_output);
    println!("src_path = {}\ntarget_path = {}", src_path, target_path);
    let blocks: u32 = matches.value_of("blocks").unwrap().parse()
        .ok().filter(|&blocks| blocks > 1027)
        .ok_or(std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid easy-fs block count"))?;
    let block_file = Arc::new(BlockFile(Mutex::new({
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(output)?;
        f.set_len(u64::from(blocks) * BLOCK_SZ as u64)?;
        f
    })));
    // 16MiB, at most 4095 files
    let efs = EasyFileSystem::create(block_file, blocks, 1);
    let root_inode = Arc::new(EasyFileSystem::root_inode(&efs));
    let mut apps: Vec<_> = read_dir(src_path)?
        .map(|entry| entry.map(|file| file.path()))
        .collect::<std::io::Result<_>>()?;
    apps.retain(|path| path.extension().and_then(|ext| ext.to_str()) == Some("rs"));
    apps.sort();
    for app in apps {
        let name = app.file_stem().unwrap().to_str().unwrap();
        let executable = if name == "initproc" { init } else { name };
        // load app data from host file system
        let mut host_file = File::open(format!("{}{}", target_path, executable))?;
        let mut all_data: Vec<u8> = Vec::new();
        host_file.read_to_end(&mut all_data).unwrap();
        // create a file in easy-fs
        let space_error = || std::io::Error::other(format!("easy-fs image is full while packing {name}"));
        let inode = root_inode.create(name).ok_or_else(space_error)?;
        if inode.write_at(0, &all_data) != all_data.len() {
            return Err(space_error());
        }
    }
    // list apps
    // for app in root_inode.ls() {
    //     println!("{}", app);
    // }
    block_cache_sync_all();
    Ok(())
}

#[test]
fn efs_test() -> std::io::Result<()> {
    let block_file = Arc::new(BlockFile(Mutex::new({
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .open("target/fs.img")?;
        f.set_len(8192 * 512).unwrap();
        f
    })));
    EasyFileSystem::create(block_file.clone(), 4096, 1);
    let efs = EasyFileSystem::open(block_file.clone());
    let root_inode = EasyFileSystem::root_inode(&efs);
    root_inode.create("filea");
    root_inode.create("fileb");
    for name in root_inode.ls() {
        println!("{}", name);
    }
    let filea = root_inode.find("filea").unwrap();
    let greet_str = "Hello, world!";
    filea.write_at(0, greet_str.as_bytes());
    //let mut buffer = [0u8; 512];
    let mut buffer = [0u8; 233];
    let len = filea.read_at(0, &mut buffer);
    assert_eq!(greet_str, core::str::from_utf8(&buffer[..len]).unwrap(),);

    let mut random_str_test = |len: usize| {
        filea.clear();
        assert_eq!(filea.read_at(0, &mut buffer), 0,);
        let mut str = String::new();
        use rand;
        // random digit
        for _ in 0..len {
            str.push(char::from('0' as u8 + rand::random::<u8>() % 10));
        }
        filea.write_at(0, str.as_bytes());
        let mut read_buffer = [0u8; 127];
        let mut offset = 0usize;
        let mut read_str = String::new();
        loop {
            let len = filea.read_at(offset, &mut read_buffer);
            if len == 0 {
                break;
            }
            offset += len;
            read_str.push_str(core::str::from_utf8(&read_buffer[..len]).unwrap());
        }
        assert_eq!(str, read_str);
    };

    random_str_test(4 * BLOCK_SZ);
    random_str_test(8 * BLOCK_SZ + BLOCK_SZ / 2);
    random_str_test(100 * BLOCK_SZ);
    random_str_test(70 * BLOCK_SZ + BLOCK_SZ / 7);
    random_str_test((12 + 128) * BLOCK_SZ);
    random_str_test(400 * BLOCK_SZ);
    random_str_test(1000 * BLOCK_SZ);
    random_str_test(2000 * BLOCK_SZ);

    Ok(())
}
