//! 构建脚本：除 Tauri 外，在 third-party/ 源码就绪时静态编译内嵌的 libtorrent 内核与 cxx 桥接。
//! 源码由 scripts/fetch-deps.sh 获取（见 docs/dev/adr/0003-embedded-libtorrent.md）；
//! 源码缺失时跳过，应用以「下载内核不可用」状态运行，其余功能不受影响。

use std::path::{Path, PathBuf};
use std::{env, fs};

fn main() {
    println!("cargo:rerun-if-changed=migrations");
    for entry in fs::read_dir("migrations").expect("读取迁移目录失败") {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "sql") {
            assert!(
                !fs::read(&path).unwrap().contains(&b'\r'),
                "{} 必须使用 LF 换行，请重新检出迁移文件",
                path.display()
            );
        }
    }
    println!("cargo::rustc-check-cfg=cfg(aninest_lt)");
    build_libtorrent();
    #[cfg(feature = "desktop")]
    {
        // tauri-build 不监视图标文件；上面一旦输出过 rerun-if-changed，Cargo 就不再因其他文件变化重跑本脚本，
        // 换了 icons/ 里的图标后 exe 内嵌的 Windows 图标资源不会更新
        println!("cargo:rerun-if-changed=icons");
        tauri_build::build();
    }
}

/// 编译选项必须在 libtorrent 与桥接代码之间完全一致，否则头文件中的结构体布局会不匹配。
fn lt_defines() -> Vec<(&'static str, Option<&'static str>)> {
    let mut d = vec![
        ("NDEBUG", None),
        ("BOOST_ASIO_ENABLE_CANCELIO", None),
        ("BOOST_ASIO_NO_DEPRECATED", None),
        ("BOOST_ASIO_HAS_STD_CHRONO", None),
        ("BOOST_EXCEPTION_DISABLE", None),
        // 不使用 I2P，减小体积与攻击面
        ("TORRENT_USE_I2P", Some("0")),
    ];
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        d.extend([
            ("WIN32_LEAN_AND_MEAN", None),
            ("_WIN32_WINNT", Some("0x0A00")),
            ("BOOST_ALL_NO_LIB", None),
            ("_SCL_SECURE_NO_DEPRECATE", None),
            ("_CRT_SECURE_NO_DEPRECATE", None),
            ("UNICODE", None),
            ("_UNICODE", None),
        ]);
    } else {
        d.push(("_FILE_OFFSET_BITS", Some("64")));
    }
    d
}

fn configure(build: &mut cc::Build, lt: &Path, boost: &Path) {
    build
        .cpp(true)
        .std("c++17")
        .include(lt.join("include"))
        .include(boost)
        .opt_level(2)
        .debug(false)
        .warnings(false);
    for (k, v) in lt_defines() {
        build.define(k, v);
    }
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        build.flag("/EHsc").flag("/bigobj").flag("/permissive-").flag("/utf-8").flag("/Zc:__cplusplus");
    } else {
        build.flag("-fexceptions").flag_if_supported("-fvisibility-inlines-hidden");
    }
}

fn build_libtorrent() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    println!("cargo:rerun-if-env-changed=ANINEST_THIRD_PARTY");
    let third_party = env::var_os("ANINEST_THIRD_PARTY")
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest.join("../third-party"));
    let lt = third_party.join("libtorrent");
    let boost = third_party.join("boost");
    let lt_version = lt.join("include/libtorrent/version.hpp");
    let boost_version = boost.join("boost/version.hpp");

    if !lt_version.exists() || !boost_version.exists() {
        // 发布构建必须包含下载内核，避免误发布一个不能下载的安装包
        println!("cargo:rerun-if-env-changed=ANINEST_ALLOW_NO_ENGINE");
        if env::var("PROFILE").as_deref() == Ok("release") && env::var_os("ANINEST_ALLOW_NO_ENGINE").is_none() {
            panic!("发布构建缺少下载内核源码：请先运行 scripts/fetch-deps.sh（确需跳过时设置 ANINEST_ALLOW_NO_ENGINE=1）");
        }
        println!("cargo:warning=未找到 third-party/libtorrent 或 boost，本次构建不含下载内核（运行 scripts/fetch-deps.sh 获取）");
        // 源码出现后需要重新运行本脚本
        println!("cargo:rerun-if-changed={}", third_party.display());
        return;
    }
    for p in [
        &lt_version,
        &boost_version,
        &manifest.join("native/lt"),
        &manifest.join("src/downloader/lt/ffi.rs"),
        &lt.join("src"),
        &lt.join("include"),
    ] {
        println!("cargo:rerun-if-changed={}", p.display());
    }

    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));

    // 1. cxx 桥接（体积小，每次重新编译）
    let mut bridge = cxx_build::bridge("src/downloader/lt/ffi.rs");
    configure(&mut bridge, &lt, &boost);
    bridge.file("native/lt/bridge.cpp").compile("aninest_lt_bridge");

    // 2. libtorrent 本体：编译耗时较长，按源码版本与编译选项做缓存
    // 源码打补丁、换 Boost、换编译器或编译参数时都要重编，只看版本号会复用旧库
    for var in ["CXX", "CXXFLAGS", "CC", "CFLAGS"] {
        println!("cargo:rerun-if-env-changed={var}");
    }
    let stamp_value = format!(
        "{}|{}|{:?}|{}|{}|{:x}",
        fs::read_to_string(&lt_version).unwrap_or_default(),
        fs::read_to_string(&boost_version).unwrap_or_default().len(),
        lt_defines(),
        env::var("TARGET").unwrap_or_default(),
        // CARGO_CFG_TARGET_FEATURE 含 crt-static 时 cc 改用 /MT，与旧的 /MD 库混链会失败
        ["CXX", "CXXFLAGS", "PROFILE", "OPT_LEVEL", "CARGO_CFG_TARGET_FEATURE"]
            .map(|v| env::var(v).unwrap_or_default())
            .join(","),
        source_fingerprint(&[lt.join("src"), lt.join("include"), lt.join("deps/try_signal")])
    );
    let stamp = out.join("libtorrent.stamp");
    let lib_name = "aninest_torrent";
    let lib_exists = out.join(format!("lib{lib_name}.a")).exists() || out.join(format!("{lib_name}.lib")).exists();
    if !(lib_exists && fs::read_to_string(&stamp).ok().as_deref() == Some(stamp_value.as_str())) {
        let mut build = cc::Build::new();
        configure(&mut build, &lt, &boost);
        build
            .define("TORRENT_BUILDING_LIBRARY", None)
            .include(lt.join("deps/try_signal"))
            .cargo_metadata(false);
        for dir in ["src", "src/kademlia", "src/ed25519"] {
            build.files(cpp_files(&lt.join(dir)));
        }
        build
            .file(lt.join("deps/try_signal/try_signal.cpp"))
            .file(lt.join("deps/try_signal/signal_error_code.cpp"));
        build.compile(lib_name);
        fs::write(&stamp, &stamp_value).expect("写入 libtorrent 构建标记");
    }
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static={lib_name}");

    match env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("windows") => {
            for lib in ["bcrypt", "mswsock", "ws2_32", "iphlpapi", "dbghelp", "crypt32"] {
                println!("cargo:rustc-link-lib={lib}");
            }
        }
        Ok("macos") => {
            println!("cargo:rustc-link-lib=framework=CoreFoundation");
            println!("cargo:rustc-link-lib=framework=SystemConfiguration");
        }
        Ok("linux") => {
            println!("cargo:rustc-link-lib=pthread");
            println!("cargo:rustc-link-lib=dl");
        }
        _ => {}
    }
    println!("cargo:rustc-cfg=aninest_lt");
}

/// 源码目录内所有文件的路径、大小与修改时间的摘要
fn source_fingerprint(dirs: &[PathBuf]) -> u64 {
    use std::hash::{Hash, Hasher};
    fn walk(dir: &Path, out: &mut Vec<(PathBuf, u64, u128)>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            match e.metadata() {
                Ok(m) if m.is_dir() => walk(&p, out),
                Ok(m) => {
                    let mtime = m
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_nanos());
                    out.push((p, m.len(), mtime));
                }
                Err(_) => {}
            }
        }
    }
    let mut files = Vec::new();
    for d in dirs {
        walk(d, &mut files);
    }
    files.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    files.hash(&mut h);
    h.finish()
}

fn cpp_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("读取 {} 失败：{e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "cpp"))
        .collect();
    files.sort();
    files
}
