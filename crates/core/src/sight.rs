//! How large a picture may be before something shrinks it on the way to
//! Claude. Claude answers in the pixels it sees, so a picture that is shrunk
//! after leaving our hands makes every click land in the wrong place.

/// Longest side, after rounding up to whole patches.
const EDGE: u32 = 1_568;
/// Number of 28 by 28 pixel patches.
const PATCHES: u32 = 1_568;

pub fn fits(width: u32, height: u32) -> bool {
    let (across, down) = (width.div_ceil(28), height.div_ceil(28));
    across * 28 <= EDGE && down * 28 <= EDGE && across * down <= PATCHES
}

/// The largest size of the same shape that Claude sees unchanged.
pub fn fit(width: u32, height: u32) -> (u32, u32) {
    let (width, height) = (width.max(1), height.max(1));
    if fits(width, height) {
        return (width, height);
    }
    if height > width {
        let (h, w) = fit(height, width);
        return (w, h);
    }
    let short = |long: u32| ((f64::from(long) * f64::from(height) / f64::from(width)).round() as u32).max(1);
    let (mut low, mut high) = (1, width);
    while low + 1 < high {
        let middle = u32::midpoint(low, high);
        if fits(middle, short(middle)) {
            low = middle
        } else {
            high = middle
        }
    }
    (low, short(low))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_common_screen_arrives_unchanged() {
        for (w, h) in [
            (1920, 1080),
            (2560, 1440),
            (3840, 2160),
            (1366, 768),
            (1280, 720), // 16:9
            (1920, 1200),
            (2560, 1600),
            (1440, 900),
            (1280, 800), // 16:10
            (2256, 1504),
            (2736, 1824),
            (1600, 1200),
            (1024, 768), // 3:2 and 4:3
            (3440, 1440),
            (5120, 1440),
            (1080, 1920),
            (1, 5000),
        ] {
            let (fw, fh) = fit(w, h);
            assert!(fits(fw, fh), "{w}x{h} became {fw}x{fh}");
            let (was, is) = (f64::from(w) / f64::from(h), f64::from(fw) / f64::from(fh));
            assert!(h > 2 * w || (was - is).abs() / was < 0.01, "{w}x{h} changed shape");
        }
        assert_eq!(fit(1920, 1080), (1456, 819));
        assert_eq!(fit(1366, 768), (1366, 768));
    }
}
