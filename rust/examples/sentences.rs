//! Read one sentence per line, with a tab between tokens. Keep empty lines.
use std::env;
use std::io::{self, BufRead, Write};

use udlex_rs::Lexicon;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bundle = env::args_os().nth(1).ok_or("expected a dictionary path")?;
    let lexicon = Lexicon::open(bundle)?;
    let mut input = io::stdin().lock().lines();
    let mut output = io::BufWriter::new(io::stdout().lock());
    loop {
        let lines = input.by_ref().take(1024).collect::<io::Result<Vec<_>>>()?;
        if lines.is_empty() {
            break;
        }
        let rows = lines
            .iter()
            .map(|line| line.split('\t').filter(|_| !line.is_empty()));
        for lemmas in lexicon.lemmatize_many(rows) {
            let mut separator = "";
            for lemma in lemmas {
                write!(output, "{separator}{lemma}")?;
                separator = "\t";
            }
            writeln!(output)?;
        }
    }
    output.flush()?;
    Ok(())
}
