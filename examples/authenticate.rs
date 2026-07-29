use capella::openanime::OpenAnimeClient;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = OpenAnimeClient::with_credentials(
        std::env::var("OPENANIME_EMAIL")?,
        std::env::var("OPENANIME_PASSWORD")?,
    )?;
    client.authenticate().await?;
    println!("OpenAnime authentication succeeded");
    Ok(())
}
