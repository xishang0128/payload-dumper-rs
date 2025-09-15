pub fn format_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    const GB: u64 = MB * 1024;

    if bytes >= GB {
        format!("{:.1}GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{:.1}MB", bytes as f64 / MB as f64)
    } else {
        format!("{:.1}KB", bytes as f64 / KB as f64)
    }
}

#[allow(dead_code)]
pub fn parse_size_string(s: &str) -> anyhow::Result<u64> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(0);
    }

    let (num_str, multiplier) = if let Some(c) = s.chars().last() {
        match c.to_ascii_uppercase() {
            'K' => (&s[..s.len() - 1], 1u64 << 10),
            'M' => (&s[..s.len() - 1], 1u64 << 20),
            'G' => (&s[..s.len() - 1], 1u64 << 30),
            _ => (s, 1),
        }
    } else {
        (s, 1)
    };

    let num: f64 = num_str
        .trim()
        .parse()
        .map_err(|_| anyhow::anyhow!("Invalid size format: {}", s))?;

    Ok((num * multiplier as f64) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_size() {
        assert_eq!(format_size(1024), "1.0KB");
        assert_eq!(format_size(1048576), "1.0MB");
        assert_eq!(format_size(1073741824), "1.0GB");
        assert_eq!(format_size(1536), "1.5KB");
    }

    #[test]
    fn test_parse_size_string() {
        assert_eq!(parse_size_string("1K").unwrap(), 1024);
        assert_eq!(parse_size_string("1M").unwrap(), 1048576);
        assert_eq!(parse_size_string("1G").unwrap(), 1073741824);
        assert_eq!(parse_size_string("1.5K").unwrap(), 1536);
        assert_eq!(parse_size_string("100").unwrap(), 100);
    }
}
