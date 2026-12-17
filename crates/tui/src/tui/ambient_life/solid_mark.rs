use codewhale_tui_kit::mark::MarkSize;
use image::{
    GrayImage, Luma,
    imageops::{FilterType, resize},
};
use ratatui::{buffer::Buffer, layout::Rect, style::Style};
use std::sync::{LazyLock, OnceLock};

const MAX_ROWS: usize = 7;
const QUADRANTS: [char; 16] = [
    ' ', '▘', '▝', '▀', '▖', '▌', '▞', '▛', '▗', '▚', '▐', '▜', '▄', '▙', '▟', '█',
];

static SOURCE: LazyLock<GrayImage> = LazyLock::new(|| {
    if let Ok(icon) = image::load_from_memory_with_format(
        include_bytes!("../../../assets/mark-96.png"),
        image::ImageFormat::Png,
    ) && icon.width() == 96
        && icon.height() == 96
    {
        return icon.crop_imm(18, 21, 62, 55).into_luma8();
    }
    let size = MarkSize::Large;
    let (cols, rows) = size.cells();
    let bits = [[1, 8], [2, 16], [4, 32], [64, 128]];
    GrayImage::from_fn(u32::from(cols) * 2, u32::from(rows) * 4, |x, y| {
        let ch = size.rows()[(y / 4) as usize]
            .chars()
            .nth((x / 2) as usize)
            .unwrap_or(' ');
        let mask = u32::from(ch).saturating_sub(0x2800);
        Luma([if mask & bits[(y % 4) as usize][(x % 2) as usize] != 0 {
            255
        } else {
            0
        }])
    })
});

pub(crate) struct SolidMark {
    width: u16,
    pub(crate) height: u16,
    cells: Vec<(u16, u16, char)>,
}

impl SolidMark {
    pub(crate) fn fitting(width: u16, height: u16) -> Option<&'static Self> {
        static MARKS: [OnceLock<SolidMark>; MAX_ROWS] = [const { OnceLock::new() }; MAX_ROWS];
        let height = height
            .min(MAX_ROWS as u16)
            .min((u32::from(width) * 4 / 9) as u16);
        if height < 3 {
            return None;
        }
        Some(MARKS[usize::from(height - 1)].get_or_init(|| {
            let width = (height * 9 + 2) / 4;
            let mask = resize(
                &*SOURCE,
                u32::from(width) * 2,
                u32::from(height) * 2,
                FilterType::Triangle,
            );
            let mut cells = Vec::new();
            for y in 0..height {
                for x in 0..width {
                    let mut index = 0;
                    for bit in 0..4 {
                        let col = u32::from(x) * 2 + bit % 2;
                        let row = u32::from(y) * 2 + bit / 2;
                        if mask[(col, row)][0] >= 116 {
                            index |= 1usize << bit;
                        }
                    }
                    if index != 0 {
                        cells.push((x, y, QUADRANTS[index]));
                    }
                }
            }
            Self {
                width,
                height,
                cells,
            }
        }))
    }

    pub(crate) fn paint(&self, area: Rect, buf: &mut Buffer, ink: impl Fn(u16) -> Style) {
        if area.width < self.width || area.height < self.height {
            return;
        }
        let left = area.x + (area.width - self.width) / 2;
        let top = area.y + (area.height - self.height) / 2;
        for &(x, y, ch) in &self.cells {
            if let Some(cell) = buf.cell_mut((left + x, top + y)) {
                cell.set_char(ch).set_style(ink(x));
            }
        }
    }
}
