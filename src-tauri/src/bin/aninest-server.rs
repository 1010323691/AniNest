//! 服务端版入口（NAS / Docker）：`cargo build --release --no-default-features --features server --bin aninest-server`

#[tokio::main]
async fn main() {
    if let Err(e) = aninest_lib::server::run().await {
        eprintln!("AniNest 启动失败：{e}");
        std::process::exit(1);
    }
}
