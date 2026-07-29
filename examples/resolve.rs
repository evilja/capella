use capella::openanime::OpenAnimeClient;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mal_id = std::env::args()
        .nth(1)
        .ok_or("usage: cargo run --example resolve -- <mal-id>")?
        .parse::<u64>()?;
    let anime = OpenAnimeClient::new()?.resolve_mal_id(mal_id).await?;
    println!("{}\t{}", anime.slug, anime.english.as_deref().unwrap_or(""));
    Ok(())
}
