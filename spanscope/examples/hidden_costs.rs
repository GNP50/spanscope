//! An import whose costs hide from a plain list of traced functions: an untraced
//! parser, a quadratic step, a file read in tiny pieces, repeated lookups, and threads
//! that wait for each other.
//!
//! It also generates `viewer/fixtures/costs.json`. The sampler needs line tables to
//! name functions and frame pointers to see their callers:
//!
//! `RUSTFLAGS="-C force-frame-pointers=yes" CARGO_PROFILE_RELEASE_DEBUG=line-tables-only \
//! cargo run --release -p spanscope --features io-tracker,sampler --example hidden_costs \
//! -- --spanscope-output profile.json`

use spanscope::trace;
use std::fs::File;
use std::hint::black_box;
use std::io::Read;
use std::path::Path;
use std::sync::Mutex;

/// Reads 16 bytes at a time: a buffered reader would need far fewer system calls.
#[trace(name = "import::read_rows")]
fn read_rows(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let mut rows = Vec::new();
    let mut piece = [0; 16];
    loop {
        match file.read(&mut piece)? {
            0 => return Ok(rows),
            read => rows.extend_from_slice(&piece[..read]),
        }
    }
}

/// Has no span, so only the sampler can tell that it takes most of the time.
#[inline(never)]
fn parse(rows: &[u8]) -> Vec<u64> {
    let checksum = |field: &[u8]| {
        (0..1_500u64).fold(7u64, |hash, round| {
            field.iter().fold(hash ^ round, |hash, byte| {
                (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01B3)
            })
        })
    };
    rows.chunks(8).map(checksum).collect()
}

/// Compares every value with every other one.
#[trace(name = "import::count_duplicates", size = values.len())]
fn count_duplicates(values: &[u64]) -> usize {
    let repeated = |(at, value): (usize, &u64)| values[..at].iter().any(|other| other == value);
    values
        .iter()
        .enumerate()
        .filter(|&entry| black_box(repeated(entry)))
        .count()
}

/// Asked for few different regions, often the same one twice in a row.
#[trace(name = "import::region_rate", memo_probe(values))]
fn region_rate(region: u32) -> u64 {
    (0..20_000).fold(u64::from(region), |rate, step| {
        black_box(rate.rotate_left(3) ^ step)
    })
}

/// Holds the lock during the work, so the other threads can only wait.
#[trace(name = "import::add_totals")]
fn add_totals(values: &[u64], totals: &Mutex<u64>) {
    for value in values {
        let mut totals = totals.lock().unwrap();
        *totals ^=
            (0..2_000_000).fold(*value, |mixed, step| black_box(mixed.rotate_left(5) ^ step));
    }
}

/// Four workers that together keep one core busy.
#[trace(root, name = "import::totals")]
fn totals(values: &[u64]) -> u64 {
    let totals = Mutex::new(0);
    let parent = spanscope::context::propagate();
    std::thread::scope(|scope| {
        for part in values.chunks(values.len().div_ceil(4)) {
            let (totals, parent) = (&totals, parent.clone());
            scope.spawn(move || {
                let _attached = parent.attach();
                add_totals(part, totals);
            });
        }
    });
    totals.into_inner().unwrap()
}

#[trace(root, name = "import::file")]
fn import(path: &Path, day: usize) -> std::io::Result<u64> {
    let rows = read_rows(path)?;
    let values = parse(&rows);
    let duplicates = count_duplicates(&values[..250 * (1 + day % 8)]);
    let rates = (0..12).map(|row| region_rate([3, 3, 3, 7, 7, 12][row / 2]));
    Ok(rates.sum::<u64>() ^ duplicates as u64)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    spanscope::config::init_from_args(std::env::args())?;
    let path = std::env::temp_dir().join(format!("hidden-costs-{}.txt", std::process::id()));
    let rows = (0..1_000).map(|row| format!("{row:07};{:07}\n", row * 31));
    std::fs::write(&path, rows.collect::<String>())?;
    for day in 0..40 {
        black_box(import(&path, day)?);
    }
    black_box(totals(&[7; 160]));
    std::fs::remove_file(&path)?;
    let path = spanscope::export::flush()?;
    println!("profile written to {}", path.display());
    Ok(())
}
