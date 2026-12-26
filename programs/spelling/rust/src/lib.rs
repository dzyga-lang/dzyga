//! The slow part of the project: distances between words.

/// How many letters to change, add or remove to get `b` from `a`.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, from) in a.chars().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, to) in b.iter().enumerate() {
            let change = corner + usize::from(from != *to);
            corner = row[j + 1];
            row[j + 1] = change.min(row[j] + 1).min(corner + 1);
        }
    }
    row[b.len()]
}

/// Known words not further than `limit`, the closest go first.
pub fn closest(word: &str, known: &[String], limit: i64) -> Result<Vec<(String, i64)>, String> {
    if limit < 0 {
        return Err(format!("the limit cannot be {limit}"));
    }
    let found = known.iter().map(|one| (one.clone(), distance(word, one) as i64));
    let mut found: Vec<_> = found.filter(|(_, distance)| *distance <= limit).collect();
    found.sort_by_key(|(_, distance)| *distance);
    Ok(found)
}

/// The words of the text in small letters.
pub fn words(text: &str) -> Vec<String> {
    let words = text.split(|c: char| !c.is_alphabetic()).filter(|word| !word.is_empty());
    words.map(str::to_lowercase).collect()
}
