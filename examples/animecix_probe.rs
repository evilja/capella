use capella::animecix::AnimeciXClient;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = AnimeciXClient::with_credentials(
        std::env::var("ACIX_TOKEN")?,
        std::env::var("ANIMECIX_EMAIL")?,
        std::env::var("ANIMECIX_PASSWORD")?,
    )?;

    client.authenticate().await?;
    let translators = client.translators().await?;
    let search = client.search("Naruto", 20).await?;
    let exact = client.resolve_mal_id("Naruto", 20).await?;
    println!(
        "AnimeciX authentication succeeded; translators={}, search_results={}, exact_mal_match={}",
        translators.len(),
        search.len(),
        exact.is_some()
    );
    Ok(())
}
