//! The accent a title's page takes from its poster. Colors are measured while artwork is decoded,
//! so a title opened from its card already has one.

use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use super::catalog;

type Rgb = [u8; 3];

/// By artwork address. `None` for artwork without a color of its own.
static MEASURED: Mutex<Option<HashMap<String, Option<Rgb>>>> = Mutex::new(None);
const MAX_MEASURED: usize = 4000;

thread_local! {
    /// The first color of a title stays, so that its page is not drawn again for another one.
    static TITLES: RefCell<HashMap<u32, Option<Rgb>>> = RefCell::default();
}

pub(super) fn record(url: String, rgba: &[u8]) {
    let color = dominant(rgba);
    let mut measured = MEASURED.lock().unwrap_or_else(PoisonError::into_inner);
    let measured = measured.get_or_insert_default();
    if measured.len() >= MAX_MEASURED {
        measured.clear();
    }
    measured.insert(url, color);
}

pub(super) fn of_title(id: u32) -> Option<Rgb> {
    if let Some(color) = TITLES.with_borrow(|titles| titles.get(&id).copied()) {
        return color;
    }
    let url = catalog::seen_poster(id)?;
    let color = {
        let measured = MEASURED.lock().unwrap_or_else(PoisonError::into_inner);
        *measured.as_ref()?.get(&url)?
    };
    TITLES.with_borrow_mut(|titles| titles.insert(id, color));
    color
}

const HUES: usize = 24;
const SAMPLES: usize = 4096;
/// The least average colorfulness of artwork that has a color of its own.
const LEAST_COLOR: f32 = 0.008;

/// The most present vivid hue.
fn dominant(rgba: &[u8]) -> Option<Rgb> {
    let step = (rgba.len() / 4 / SAMPLES).max(1);
    // Weight, and the weighted sum of the colors.
    let mut hues = [(0.0_f32, [0.0_f32; 3]); HUES];
    let mut sampled = 0;
    for pixel in rgba.chunks_exact(4).step_by(step) {
        sampled += 1;
        if pixel[3] < 128 {
            continue;
        }
        let rgb = [pixel[0], pixel[1], pixel[2]].map(f32::from);
        let max = rgb[0].max(rgb[1]).max(rgb[2]);
        let chroma = max - rgb[0].min(rgb[1]).min(rgb[2]);
        if chroma <= 0.0 {
            continue;
        }
        let sector = if max == rgb[0] {
            ((rgb[1] - rgb[2]) / chroma).rem_euclid(6.0)
        } else if max == rgb[1] {
            (rgb[2] - rgb[0]) / chroma + 2.0
        } else {
            (rgb[0] - rgb[1]) / chroma + 4.0
        };
        // Squared, so that much dull skin or sky does not outweigh the color that stands out.
        let weight = (chroma / 255.0).powi(2);
        let hue = &mut hues[(sector / 6.0 * HUES as f32) as usize % HUES];
        hue.0 += weight;
        for (sum, value) in hue.1.iter_mut().zip(rgb) {
            *sum += value * weight;
        }
    }
    // A hue on the edge of two ranges counts with both.
    let (weight, sum) = (0..HUES)
        .map(|at| {
            let mut total = (0.0, [0.0; 3]);
            for near in [at + HUES - 1, at, at + 1] {
                let (weight, sum) = hues[near % HUES];
                total.0 += weight;
                for (total, value) in total.1.iter_mut().zip(sum) {
                    *total += value;
                }
            }
            total
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))?;
    if weight <= 0.0 || weight < LEAST_COLOR * sampled as f32 {
        return None;
    }
    Some(sum.map(|value| (value / weight).round() as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dominant_color_is_the_vivid_one_and_gray_artwork_has_none() {
        let picture = |parts: &[([u8; 4], usize)]| -> Vec<u8> {
            parts
                .iter()
                .flat_map(|&(pixel, count)| std::iter::repeat_n(pixel, count))
                .flatten()
                .collect()
        };
        let gray = [90, 90, 90, 255];
        assert_eq!(dominant(&[]), None);
        assert_eq!(dominant(&picture(&[(gray, 900)])), None);
        assert_eq!(dominant(&picture(&[([255, 0, 0, 0], 900)])), None);
        let art = picture(&[
            (gray, 600),
            ([200, 170, 150, 255], 300),
            ([30, 60, 220, 255], 200),
        ]);
        assert_eq!(dominant(&art), Some([30, 60, 220]));
    }
}
