//! Time udlex from Rust as `new_text.py` times it from Python: `new-text BUNDLE ISO TEXT`.

use std::hint::black_box;
use std::time::Instant;

const WORDS: usize = 20_000;
const BATCH: usize = 256;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let [_, bundle, iso, text] = &std::env::args().collect::<Vec<_>>()[..] else {
        return Err("usage: new-text BUNDLE ISO TEXT".into());
    };
    let (mut batches, mut batch, mut words) = (Vec::new(), Vec::<String>::new(), 0);
    for line in std::fs::read_to_string(text)?.lines() {
        let row: serde_json::Value = serde_json::from_str(line)?;
        let tokens: Vec<String> = serde_json::from_value(row["tokens"].clone())?;
        words += tokens.len();
        batch.extend(tokens);
        if batch.len() >= BATCH {
            batches.push(std::mem::take(&mut batch));
        }
        if words >= WORDS {
            break;
        }
    }
    if !batch.is_empty() {
        batches.push(batch);
    }
    let batches: Vec<Vec<&str>> = batches
        .iter()
        .map(|batch| batch.iter().map(String::as_str).collect())
        .collect();
    let lexicon = udlex_rs::load(bundle, iso)?;
    black_box(lexicon.lemmatize(&["a"]));
    let (mut times, mut memory) = (Vec::new(), 0);
    for _ in 0..5 {
        let start = Instant::now();
        for batch in &batches {
            black_box(lexicon.lemmatize(batch));
        }
        times.push(start.elapsed().as_secs_f64() * 1e9 / words as f64);
        if memory == 0 {
            let status = std::fs::read_to_string("/proc/self/status")?;
            let line = status.lines().find(|line| line.starts_with("VmRSS:"));
            let field = line.and_then(|line| line.split_whitespace().nth(1));
            memory = field.ok_or("no VmRSS")?.parse::<usize>()? * 1024;
        }
    }
    let first = times.remove(0);
    times.sort_by(f64::total_cmp);
    let again = f64::midpoint(times[1], times[2]);
    println!(
        "{}",
        serde_json::json!({"words": words, "first": first, "again": again, "rss": memory})
    );
    Ok(())
}
