use crate::state::IconState;

pub const ICON_SIZE: usize = 32;

/// Generates a 32x32 RGBA pixel buffer of a coffee cup tray icon.
///
/// - `Inactive`: Cool gray cup (no steam)
/// - `ActiveIndefinite`: Warm coffee-brown cup with rising steam wisps
/// - `ActiveTimed`: Warm coffee-brown cup with rising steam + amber timer badge
pub fn render_icon_rgba(state: IconState) -> Vec<u8> {
    let mut pixels = vec![0u8; ICON_SIZE * ICON_SIZE * 4];

    let (cup_color, rim_color, steam_color, draw_steam, draw_timer_badge) = match state {
        IconState::Inactive => (
            [140u8, 146, 156, 255], // cool gray
            [185u8, 190, 198, 255],
            [0, 0, 0, 0],
            false,
            false,
        ),
        IconState::ActiveIndefinite => (
            [156u8, 92, 46, 255], // warm coffee brown
            [218u8, 160, 109, 255],
            [245u8, 222, 185, 235],
            true,
            false,
        ),
        IconState::ActiveTimed => (
            [156u8, 92, 46, 255], // warm coffee brown
            [218u8, 160, 109, 255],
            [245u8, 222, 185, 235],
            true,
            true,
        ),
    };

    // Draw saucer (y: 26..=28, x: 4..=24)
    fill_rounded_rect(&mut pixels, 4, 26, 24, 28, cup_color);

    // Draw cup body (y: 12..=25, tapered slightly at bottom)
    for y in 12..=25 {
        let inset = if y >= 23 {
            2
        } else if y >= 20 {
            1
        } else {
            0
        };
        let x0 = 6 + inset;
        let x1 = 22 - inset;
        for x in x0..=x1 {
            let color = if y == 12 || y == 13 {
                rim_color
            } else {
                cup_color
            };
            set_pixel(&mut pixels, x, y, color);
        }
    }

    // Draw cup handle (ring on the right side, x: 22..=27, y: 14..=22)
    for y in 14..=22 {
        for x in 22..=27 {
            let dx = x as f32 - 23.0;
            let dy = (y as f32 - 18.0) * 1.05;
            let dist = (dx * dx + dy * dy).sqrt();
            if (2.3..=4.3).contains(&dist) && x >= 22 {
                set_pixel(&mut pixels, x, y, cup_color);
            }
        }
    }

    // Draw rising steam wisps when active
    if draw_steam {
        for &(base_x, phase) in &[(10i32, 0.0f32), (14i32, 1.5f32), (18i32, 0.8f32)] {
            for y in 3..=10 {
                let wave = ((y as f32 * 0.75 + phase).sin() * 0.9).round() as i32;
                let x = (base_x + wave) as usize;
                set_pixel(&mut pixels, x, y, steam_color);
                if x + 1 < ICON_SIZE {
                    let mut soft = steam_color;
                    soft[3] = 150;
                    blend_pixel(&mut pixels, x + 1, y, soft);
                }
            }
        }
    }

    // Draw amber timer indicator dot in top-right corner when timed
    if draw_timer_badge {
        let cx = 25.0f32;
        let cy = 7.0f32;
        for y in 1..=13 {
            for x in 19..=31 {
                let dx = x as f32 - cx;
                let dy = y as f32 - cy;
                let dist = (dx * dx + dy * dy).sqrt();
                if dist <= 5.2 {
                    let color = if dist <= 3.7 {
                        [255u8, 196, 46, 255] // bright amber gold
                    } else {
                        [90u8, 52, 18, 255] // dark outline for contrast
                    };
                    set_pixel(&mut pixels, x, y, color);
                }
            }
        }
        // Tiny clock hands inside the badge
        set_pixel(&mut pixels, 25, 5, [50, 30, 10, 255]);
        set_pixel(&mut pixels, 25, 6, [50, 30, 10, 255]);
        set_pixel(&mut pixels, 25, 7, [50, 30, 10, 255]);
        set_pixel(&mut pixels, 26, 7, [50, 30, 10, 255]);
        set_pixel(&mut pixels, 27, 7, [50, 30, 10, 255]);
    }

    pixels
}

fn fill_rounded_rect(pixels: &mut [u8], x0: usize, y0: usize, x1: usize, y1: usize, color: [u8; 4]) {
    for y in y0..=y1 {
        for x in x0..=x1 {
            let is_corner = (x == x0 || x == x1) && (y == y0 || y == y1);
            if !is_corner {
                set_pixel(pixels, x, y, color);
            }
        }
    }
}

fn set_pixel(pixels: &mut [u8], x: usize, y: usize, color: [u8; 4]) {
    if x >= ICON_SIZE || y >= ICON_SIZE {
        return;
    }
    let idx = (y * ICON_SIZE + x) * 4;
    pixels[idx..idx + 4].copy_from_slice(&color);
}

fn blend_pixel(pixels: &mut [u8], x: usize, y: usize, color: [u8; 4]) {
    if x >= ICON_SIZE || y >= ICON_SIZE {
        return;
    }
    let idx = (y * ICON_SIZE + x) * 4;
    if pixels[idx + 3] == 0 {
        pixels[idx..idx + 4].copy_from_slice(&color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_have_expected_buffer_size_and_differ() {
        let inactive = render_icon_rgba(IconState::Inactive);
        let active = render_icon_rgba(IconState::ActiveIndefinite);
        let timed = render_icon_rgba(IconState::ActiveTimed);

        assert_eq!(inactive.len(), ICON_SIZE * ICON_SIZE * 4);
        assert_eq!(active.len(), ICON_SIZE * ICON_SIZE * 4);
        assert_eq!(timed.len(), ICON_SIZE * ICON_SIZE * 4);
        assert_ne!(inactive, active);
        assert_ne!(active, timed);
    }
}
