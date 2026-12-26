use crate::Error;

/// How an image fills a box of another shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Fit {
    /// The whole image, as large as the box allows. Its shape does not change.
    #[default]
    Contain,
    /// Fills the box and cuts what is left over, equally on both sides.
    Cover,
    /// Fills the box and changes the shape of the image.
    Stretch,
}

/// What to cut from the source and the size to produce from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    /// `x`, `y`, `width` and `height` of the part of the source to use.
    pub crop: (usize, usize, usize, usize),
    /// Width and height of the result.
    pub size: (usize, usize),
}

/// Works out how a `source` size fits into a `target` box.
pub fn fit(source: (usize, usize), target: (usize, usize), mode: Fit) -> Result<Placement, Error> {
    let ((sw, sh), (tw, th)) = (source, target);
    if sw == 0 || sh == 0 || tw == 0 || th == 0 {
        return Err(Error::InvalidSize);
    }
    // `a * b / c`, rounded, at least 1.
    let scale = |a: usize, b: usize, c: usize| {
        let v = (a as u128 * b as u128 + c as u128 / 2) / c as u128;
        usize::try_from(v.max(1)).map_err(|_| Error::TooLarge)
    };
    // Compares the shapes without rounding: is the source wider than the box?
    let wider = sw as u128 * th as u128 > tw as u128 * sh as u128;
    let whole = (0, 0, sw, sh);
    Ok(match mode {
        Fit::Stretch => Placement { crop: whole, size: target },
        Fit::Contain if wider => Placement { crop: whole, size: (tw, scale(sh, tw, sw)?) },
        Fit::Contain => Placement { crop: whole, size: (scale(sw, th, sh)?, th) },
        Fit::Cover => {
            let (w, h) = if wider {
                (scale(sh, tw, th)?.min(sw), sh)
            } else {
                (sw, scale(sw, th, tw)?.min(sh))
            };
            Placement { crop: ((sw - w) / 2, (sh - h) / 2, w, h), size: target }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes() {
        let size = |s, t, m| fit(s, t, m).unwrap().size;
        assert_eq!(size((1920, 1080), (640, 640), Fit::Contain), (640, 360));
        assert_eq!(size((1080, 1920), (640, 640), Fit::Contain), (360, 640));
        assert_eq!(size((5000, 1), (10, 10), Fit::Contain), (10, 1));
        assert_eq!(size((3, 5), (10, 10), Fit::Stretch), (10, 10));
        let cover = fit((1920, 1080), (500, 500), Fit::Cover).unwrap();
        assert_eq!(cover, Placement { crop: (420, 0, 1080, 1080), size: (500, 500) });
        let cover = fit((1080, 1920), (500, 500), Fit::Cover).unwrap();
        assert_eq!(cover, Placement { crop: (0, 420, 1080, 1080), size: (500, 500) });
        assert_eq!(fit((0, 1), (1, 1), Fit::Cover), Err(Error::InvalidSize));
        for mode in [Fit::Contain, Fit::Cover, Fit::Stretch] {
            for (s, t) in [((7, 3), (13, 5)), ((1, 999), (999, 1)), ((640, 480), (641, 481))] {
                let p = fit(s, t, mode).unwrap();
                assert!(p.crop.0 + p.crop.2 <= s.0 && p.crop.1 + p.crop.3 <= s.1);
                assert!(p.size.0 <= t.0 && p.size.1 <= t.1, "{mode:?} {s:?} {t:?} {p:?}");
            }
        }
    }
}
