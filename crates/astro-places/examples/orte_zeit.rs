//! Misst die Ortssuche: `cargo run --release -p astro-places --example orte_zeit -- Fulda`
fn main() {
    for query in std::env::args().skip(1) {
        for _ in 0..2 {
            let start = std::time::Instant::now();
            let found = astro_places::search(&query, 8);
            println!("{query}: {:?}, {:?}", start.elapsed(), found.iter().map(|town| (&town.name, &town.region)).collect::<Vec<_>>());
        }
    }
}
