#[tokio::main]
async fn main() -> anyhow::Result<()> {
    peltymail::cli().await
}
