use capella::anizm::AnizmClient;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = AnizmClient::with_credentials(
        std::env::var("ANIZM_EMAIL")?,
        std::env::var("ANIZM_PASSWORD")?,
    )?;

    eprintln!("authenticating...");
    client.authenticate().await?;
    eprintln!("searching...");
    let search = client.search("naruto").await?;
    eprintln!("loading publishing catalog...");
    let catalog = client.publishing_catalog().await?;
    println!(
        "Anizm authentication succeeded; search_results={}, anime_options={}, fansub_options={}",
        search.data.len(),
        catalog.anime.len(),
        catalog.fansubs.len()
    );

    if let Some(anime) = catalog.anime.first() {
        let episodes = client.episodes_for_anime(anime.id).await?;
        println!("first_anime_episode_options={}", episodes.len());
        if let Some(episode) = episodes.first() {
            let relations = client.translation_relations(anime.id, episode.id).await?;
            println!("first_episode_translation_options={}", relations.len());
        }
    }
    Ok(())
}
