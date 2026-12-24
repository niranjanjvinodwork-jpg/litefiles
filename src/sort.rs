use std::cmp::Ordering;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Size,
    Modified,
}

impl SortKey {
    pub fn label(self) -> &'static str {
        match self {
            SortKey::Name => "Name",
            SortKey::Size => "Size",
            SortKey::Modified => "Modified",
        }
    }

    pub fn next(self) -> Self {
        match self {
            SortKey::Name => SortKey::Size,
            SortKey::Size => SortKey::Modified,
            SortKey::Modified => SortKey::Name,
        }
    }
}

/// Zero-allocation natural comparison (ASCII case-insensitive).
/// Treats contiguous ASCII digit runs numerically so `file2` < `file10`.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut i = 0;
    let mut j = 0;

    while i < ab.len() && j < bb.len() {
        let ca = ab[i];
        let cb = bb[j];

        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            // Skip leading zeros while tracking run length
            let a_start = i;
            while i < ab.len() && ab[i] == b'0' {
                i += 1;
            }
            let a_sig = i;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }

            let b_start = j;
            while j < bb.len() && bb[j] == b'0' {
                j += 1;
            }
            let b_sig = j;
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }

            let a_len = i - a_sig;
            let b_len = j - b_sig;
            match a_len.cmp(&b_len) {
                Ordering::Equal => {
                    match ab[a_sig..i].cmp(&bb[b_sig..j]) {
                        Ordering::Equal => {
                            // Fewer leading zeros sorts earlier for determinism
                            let a_zeros = a_sig - a_start;
                            let b_zeros = b_sig - b_start;
                            if a_zeros != b_zeros {
                                return a_zeros.cmp(&b_zeros);
                            }
                        }
                        ord => return ord,
                    }
                }
                ord => return ord,
            }
        } else {
            let la = ca.to_ascii_lowercase();
            let lb = cb.to_ascii_lowercase();
            if la != lb {
                return la.cmp(&lb);
            }
            i += 1;
            j += 1;
        }
    }

    match ab.len().cmp(&bb.len()) {
        Ordering::Equal => a.cmp(b),
        ord => ord,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order_numbers() {
        let mut items = vec!["file10.txt", "file2.txt", "file1.txt", "File03.txt", "file20.txt"];
        items.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            items,
            vec!["file1.txt", "file2.txt", "File03.txt", "file10.txt", "file20.txt"]
        );
    }

    #[test]
    fn natural_order_mixed() {
        let mut items = vec!["z", "a10", "a2", "a2b", "a2a", "A1"];
        items.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(items, vec!["A1", "a2", "a2a", "a2b", "a10", "z"]);
    }

    #[test]
    fn natural_order_huge_numbers_no_overflow() {
        let a = "v99999999999999999999999999";
        let b = "v100000000000000000000000000";
        assert_eq!(natural_cmp(a, b), Ordering::Less);
    }
}
