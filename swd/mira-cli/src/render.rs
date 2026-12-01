// SPDX-License-Identifier: Apache-2.0
//! Plain-text tables (header, dashed rule, aligned columns) and number formatting.

/// Render a table. `aligns` has one char per column: `l` or `r`.
pub fn table(headers: &[&str], aligns: &str, rows: &[Vec<String>]) -> String {
    let aligns: Vec<char> = aligns.chars().collect();
    let mut width: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for r in rows {
        for (i, c) in r.iter().enumerate() {
            width[i] = width[i].max(c.chars().count());
        }
    }
    let line = |cells: Vec<&str>| -> String {
        let mut s = String::new();
        for (i, c) in cells.iter().enumerate() {
            if i > 0 {
                s.push_str("  ");
            }
            let w = width[i];
            let right = aligns.get(i) == Some(&'r');
            let last = i + 1 == cells.len();
            if right {
                s.push_str(&format!("{c:>w$}"));
            } else if last {
                s.push_str(c);
            } else {
                s.push_str(&format!("{c:<w$}"));
            }
        }
        s.trim_end().to_string() + "\n"
    };
    let mut out = line(headers.to_vec());
    out.push_str(&line(
        width
            .iter()
            .map(|w| "-".repeat(*w))
            .collect::<Vec<_>>()
            .iter()
            .map(String::as_str)
            .collect(),
    ));
    for r in rows {
        out.push_str(&line(r.iter().map(String::as_str).collect()));
    }
    out
}

/// Mb/s -> `400G`, `1.5G`, `500M`.
pub fn speed(mbps: f64) -> String {
    if mbps >= 1000.0 {
        let g = mbps / 1000.0;
        if (g - g.round()).abs() < 0.05 {
            format!("{}G", g.round() as u64)
        } else {
            format!("{g:.1}G")
        }
    } else if (mbps - mbps.round()).abs() < 0.05 {
        format!("{}M", mbps.round() as u64)
    } else {
        format!("{mbps:.1}M")
    }
}

/// Rate in Mb/s with a unit, `0.0` shown as `0`.
pub fn rate(mbps: f64) -> String {
    if mbps >= 1000.0 {
        format!("{:.2} Gb/s", mbps / 1000.0)
    } else {
        format!("{mbps:.2} Mb/s")
    }
}

/// Bytes -> `256.0 KiB` style.
pub fn bytes_human(b: f64) -> String {
    const U: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = b;
    let mut i = 0;
    while v >= 1024.0 && i + 1 < U.len() {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{} B", v as u64)
    } else {
        format!("{v:.1} {}", U[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_layout() {
        let t = table(
            &["Name", "N"],
            "lr",
            &[
                vec!["ab".into(), "5".into()],
                vec!["c".into(), "1234".into()],
            ],
        );
        assert_eq!(t, "Name     N\n----  ----\nab       5\nc     1234\n");
    }

    #[test]
    fn formats() {
        assert_eq!(speed(400_000.0), "400G");
        assert_eq!(speed(1500.0), "1.5G");
        assert_eq!(speed(500.0), "500M");
        assert_eq!(rate(250.0), "250.00 Mb/s");
        assert_eq!(rate(2500.0), "2.50 Gb/s");
        assert_eq!(bytes_human(512.0), "512 B");
        assert_eq!(bytes_human(262144.0), "256.0 KiB");
    }
}
