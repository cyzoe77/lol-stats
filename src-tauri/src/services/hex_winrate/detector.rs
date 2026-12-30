use super::DetectionMode;

// 高精度方案限定卡片底色，R 允许到 3，兼容部分截图的轻微颜色偏移。
const CORE_DARK_LUMA_LIMIT: f32 = 24.0;
const CORE_DARK_RED_LIMIT: u8 = 3;
const CORE_DARK_GREEN_LIMIT: u8 = 24;
const CORE_DARK_BLUE_LIMIT: u8 = 24;
const TOLERANT_DARK_LUMA_LIMIT: f32 = 32.0;
const TOLERANT_DARK_RED_LIMIT: u8 = 5;
const TOLERANT_DARK_GREEN_LIMIT: u8 = 30;
const TOLERANT_DARK_BLUE_LIMIT: u8 = 30;
const COMPATIBLE_DARK_LUMA_LIMIT: f32 = 58.0;
const CENTER_SCAN_Y_START: f32 = 0.55;
const CENTER_SCAN_Y_END: f32 = 0.64;
const COLUMN_DARK_RATIO_LIMIT: f32 = 0.45;
const CENTER_SEARCH_OFFSET_TO_CARD_WIDTH: f32 = 0.08;
const CARD_SUPPORT_HALF_WIDTH_TO_SPACING: f32 = 0.46;
const CARD_SUPPORT_TOLERANT_RATIO: f32 = 0.30;
const CARD_SUPPORT_CORE_RATIO: f32 = 0.08;
const CARD_SUPPORT_CONTIGUOUS_RATIO: f32 = 0.42;
// A-H 样图的主体外框布局，以游戏画面高度统一缩放，不包含阴影和光晕。
const REFERENCE_HEIGHT: f32 = 1080.0;
const CARD_WIDTH: f32 = 320.0;
const CARD_HEIGHT: f32 = 528.0;
const CARD_SPACING: f32 = 368.0;
const CARD_TOP: f32 = 192.0;
const TITLE_INSET_X: f32 = 38.0;
const TITLE_TOP: f32 = 424.0;
const TITLE_BOTTOM: f32 = 462.0;
// 留出多行说明和可选的识别名称，收益率位于卡片下方的空白处。
const LABEL_CENTER_Y: f32 = 640.0;
// 兼容方案保留旧版的深色区域搜索、实测间距和内容框比例。
const COMPATIBLE_CENTER_SEARCH_HALF_WIDTH: f32 = 0.10;
const COMPATIBLE_SPACING_MIN_RATIO: f32 = 0.14;
const COMPATIBLE_SPACING_MAX_RATIO: f32 = 0.24;
const COMPATIBLE_SPACING_ASYMMETRY_LIMIT: f32 = 0.12;
const COMPATIBLE_HEIGHT_TO_WIDTH: f32 = 1.65;
const COMPATIBLE_CONTENT_WIDTH_TO_SPACING: f32 = 0.75;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Rect {
    pub(crate) left: i32,
    pub(crate) top: i32,
    pub(crate) right: i32,
    pub(crate) bottom: i32,
}

impl Rect {
    pub(crate) fn width(self) -> i32 {
        self.right - self.left
    }

    pub(crate) fn height(self) -> i32 {
        self.bottom - self.top
    }

    fn clip(self, width: i32, height: i32) -> Self {
        Self {
            left: self.left.clamp(0, width),
            top: self.top.clamp(0, height),
            right: self.right.clamp(0, width),
            bottom: self.bottom.clamp(0, height),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct CardDetection {
    pub(crate) card_rects: Vec<Rect>,
    pub(crate) title_rects: Vec<Rect>,
    pub(crate) label_centers: Vec<(i32, i32)>,
}

#[derive(Debug, Clone, Copy)]
struct DarkRun {
    left: i32,
    right: i32,
}

impl DarkRun {
    fn width(self) -> i32 {
        self.right - self.left
    }

    fn center(self) -> f32 {
        (self.left + self.right) as f32 / 2.0
    }
}

/// 先从画面确定选牌数量和标题行。普通三选一在光效遮挡时仍走原方案。
pub(crate) fn detect_cards(
    bgra: &[u8],
    width: i32,
    height: i32,
    mode: DetectionMode,
) -> Option<CardDetection> {
    if width < 960 || height < 540 || bgra.len() < width as usize * height as usize * 4 {
        return None;
    }

    if let Some(layout) = detect_measured_row(bgra, width, height, mode) {
        return Some(layout);
    }

    let scan_top = (height as f32 * CENTER_SCAN_Y_START).round() as i32;
    let scan_bottom = (height as f32 * CENTER_SCAN_Y_END).round() as i32;
    if scan_bottom <= scan_top {
        return None;
    }

    let mut dark_columns = build_dark_columns(bgra, width, scan_top, scan_bottom, mode);
    close_short_gaps(&mut dark_columns, 4);
    match mode {
        DetectionMode::HighPrecision => {
            detect_height_scaled_cards(bgra, width, height, &dark_columns)
        }
        DetectionMode::Compatibility => {
            detect_dark_region_cards(bgra, width, height, &dark_columns)
        }
    }
}

// 烬的四选一中间是空隙。额外选牌也可能整体移动或缩放。仅在卡片底色、
// 等间距和多张标题互相印证时使用实测位置，不依赖英雄等级或上一轮选牌。
fn detect_measured_row(
    bgra: &[u8],
    width: i32,
    height: i32,
    mode: DetectionMode,
) -> Option<CardDetection> {
    // 稀疏采样跨过描述区，避免依赖某一条底边、刷新按钮或被高亮的单张牌。
    let mut dark = vec![false; width as usize];
    for (x, column) in dark.iter_mut().enumerate() {
        let mut matches = 0;
        let mut core = 0;
        for i in 0..17 {
            let y = height * (450 + i * 9) / 1000;
            let rgb = pixel(bgra, width, x as i32, y);
            matches += i32::from(is_tolerant_dark(rgb, mode));
            core += i32::from(is_core_dark(rgb));
        }
        *column = matches >= 8 && (mode == DetectionMode::Compatibility || core >= 2);
    }
    close_short_gaps(&mut dark, (height / 180).max(3) as usize);
    let runs = contiguous_runs(&dark, height / 10, height * 37 / 100);
    let mid = width as f32 / 2.0;
    for count in [4, 3] {
        let half_span = (count - 1) as f32 / 2.0;
        // 两张外侧牌可互相校准；其中一张被悬停光效盖住时，另一张仍可作锚点。
        for anchor in &runs {
            let pitch = (anchor.center() - mid).abs() / half_span;
            if !(0.22..=0.41).contains(&(pitch / height as f32)) {
                continue;
            }
            let mut visible = 0;
            let mut first = None;
            let mut last = None;
            for slot in 0..count {
                let expected = mid + (slot as f32 - half_span) * pitch;
                if let Some(run) = runs.iter().find(|run| {
                    (run.center() - expected).abs() <= pitch * 0.085
                        && (0.35..=0.98).contains(&(run.width() as f32 / pitch))
                }) {
                    first.get_or_insert((slot, run.center()));
                    last = Some((slot, run.center()));
                    visible += 1;
                } else if count == 3 && slot == 1 {
                    break;
                }
            }
            if visible < count - 1 {
                continue;
            }
            let ((lo, left), (hi, right)) = first.zip(last)?;
            let spacing = (right - left) / (hi - lo) as f32;
            let max_spacing = (width - 1) as f32 / (2.0 * half_span + CARD_WIDTH / CARD_SPACING);
            if spacing > max_spacing * 1.02 {
                continue;
            }
            let spacing = spacing.min(max_spacing);
            // 边缘发光会使深色区域偏移数像素。用整行中线消除该误差。
            let start = mid - half_span * spacing;
            let centers: Vec<_> = (0..count).map(|i| start + i as f32 * spacing).collect();
            let scale = spacing / CARD_SPACING;

            let title_y = shared_title_y(bgra, width, height, &centers, spacing);
            let reference_y = (TITLE_TOP + TITLE_BOTTOM) * 0.5;
            let measured_y = match title_y {
                Some(y) => y,
                // 四个深色槽位都清晰、标题仍在淡入时，先预定位，仍须 OCR 确认才显示。
                None if count == 4 && visible == 4 => {
                    reference_y * height as f32 / REFERENCE_HEIGHT
                }
                None => continue,
            };
            let shift = (measured_y - reference_y * scale).round() as i32;
            if let Some(row) = scaled_row(width, height, &centers, scale, shift) {
                return Some(row);
            }
        }
    }
    None
}

fn shared_title_y(
    bgra: &[u8],
    width: i32,
    height: i32,
    centers: &[f32],
    spacing: f32,
) -> Option<f32> {
    let top = height * 31 / 100;
    let bottom = height * 52 / 100;
    let half_width = (spacing * 0.33) as i32;
    let mut rows = Vec::with_capacity((bottom - top) as usize);
    for y in top..bottom {
        let mut votes = 0;
        for &center in centers {
            let x = center.round() as i32;
            let bright = (x - half_width..x + half_width)
                .filter(|&x| luma(pixel(bgra, width, x, y)) >= 155.0)
                .count() as f32;
            // 排除稀疏噪点、标签底色和贯穿全卡的亮线。
            if bright >= (spacing * 0.01).max(2.0) && bright < spacing * 0.46 {
                votes += 1;
            }
        }
        rows.push(votes >= 2);
    }
    close_short_gaps(&mut rows, 1);
    let expected_y = height as f32 * (TITLE_TOP + TITLE_BOTTOM) / (2.0 * REFERENCE_HEIGHT);
    contiguous_runs(
        &rows,
        (spacing * 0.038).ceil() as i32,
        (spacing * 0.080).round() as i32,
    )
    .into_iter()
    .min_by_key(|run| {
        let distance = (top as f32 + run.center() - expected_y).abs();
        let size_error = (run.width() as f32 - spacing * 0.052).abs();
        (distance + size_error * 6.0).round() as i32
    })
    .map(|run| top as f32 + run.center())
}

fn detect_height_scaled_cards(
    bgra: &[u8],
    width: i32,
    height: i32,
    dark_columns: &[bool],
) -> Option<CardDetection> {
    let mode = DetectionMode::HighPrecision;
    let scale = height as f32 / REFERENCE_HEIGHT;
    let card_width = (CARD_WIDTH * scale).round() as i32;
    let spacing = CARD_SPACING * scale;
    let runs = contiguous_runs(
        dark_columns,
        (card_width as f32 * 0.25).round() as i32,
        (card_width as f32 * 1.10).round() as i32,
    );
    let center = select_center_run(
        &runs,
        width,
        card_width as f32 * CENTER_SEARCH_OFFSET_TO_CARD_WIDTH,
        card_width as f32 * 0.75,
    )?;
    let card_centers = [
        center.center() - spacing,
        center.center(),
        center.center() + spacing,
    ];
    if !has_card_support(bgra, width, height, card_centers[1], spacing, mode)
        || (!has_card_support(bgra, width, height, card_centers[0], spacing, mode)
            && !has_card_support(bgra, width, height, card_centers[2], spacing, mode))
    {
        return None;
    }

    scaled_row(width, height, &card_centers, scale, 0)
}

fn scaled_row(
    width: i32,
    height: i32,
    card_centers: &[f32],
    scale: f32,
    offset_y: i32,
) -> Option<CardDetection> {
    let card_width = (CARD_WIDTH * scale).round() as i32;
    let card_height = (CARD_HEIGHT * scale).round() as i32;
    let card_top = (CARD_TOP * scale).round() as i32 + offset_y;
    let mut card_rects = Vec::with_capacity(card_centers.len());
    let mut title_rects = Vec::with_capacity(card_centers.len());
    let mut label_centers = Vec::with_capacity(card_centers.len());
    for &center_x in card_centers {
        let center_x = center_x.round() as i32;
        let card_left = center_x - card_width / 2;
        let card = Rect {
            left: card_left,
            top: card_top,
            right: card_left + card_width,
            bottom: card_top + card_height,
        }
        .clip(width, height);
        if card.width() != card_width || card.height() != card_height {
            return None;
        }

        let title = Rect {
            left: card.left + (TITLE_INSET_X * scale).round() as i32,
            top: (TITLE_TOP * scale).round() as i32 + offset_y,
            right: card.right - (TITLE_INSET_X * scale).round() as i32,
            bottom: (TITLE_BOTTOM * scale).round() as i32 + offset_y,
        }
        .clip(width, height);
        if title.width() < 12 || title.height() < 8 {
            return None;
        }

        card_rects.push(card);
        title_rects.push(title);
        label_centers.push((center_x, (LABEL_CENTER_Y * scale).round() as i32 + offset_y));
    }

    Some(CardDetection {
        card_rects,
        title_rects,
        label_centers,
    })
}

fn detect_dark_region_cards(
    bgra: &[u8],
    width: i32,
    height: i32,
    dark_columns: &[bool],
) -> Option<CardDetection> {
    let runs = contiguous_runs(
        dark_columns,
        (width as f32 * 0.045).round() as i32,
        (width as f32 * 0.20).round() as i32,
    );
    let center = select_center_run(
        &runs,
        width,
        width as f32 * COMPATIBLE_CENTER_SEARCH_HALF_WIDTH,
        width as f32 * 0.115,
    )?;
    let card_centers = measure_card_centers(&runs, center, bgra, width, height)?;
    let average_spacing = (card_centers[2] - card_centers[0]) / 2.0;
    // 四选一的两个内侧槽位都可能落入旧版的宽松中心搜索区。
    if (center.center() - width as f32 / 2.0).abs() > average_spacing * 0.25 {
        return None;
    }
    let card_width = (average_spacing * COMPATIBLE_CONTENT_WIDTH_TO_SPACING).round() as i32;
    let card_height = (card_width as f32 * COMPATIBLE_HEIGHT_TO_WIDTH).round() as i32;
    if card_width < width / 12 || card_height <= card_width {
        return None;
    }

    let center_x = center.center().round() as i32;
    let bottom_edge = find_bottom_edge(bgra, width, height, center_x, card_width)?;
    let card_top = bottom_edge - card_height;
    if card_top < 0 || bottom_edge > height {
        return None;
    }

    let mut card_rects = Vec::with_capacity(card_centers.len());
    let mut title_rects = Vec::with_capacity(card_centers.len());
    let mut label_centers = Vec::with_capacity(card_centers.len());
    for center_x in card_centers {
        let center_x = center_x.round() as i32;
        let card = Rect {
            left: center_x - card_width / 2,
            top: card_top,
            right: center_x + card_width / 2,
            bottom: card_top + card_height,
        }
        .clip(width, height);
        if card.width() <= 0 || card.height() <= 0 {
            return None;
        }

        let title = Rect {
            left: card.left + (card.width() as f32 * 0.12).round() as i32,
            top: card.top + (card.height() as f32 * 0.395).round() as i32,
            right: card.right - (card.width() as f32 * 0.12).round() as i32,
            bottom: card.top + (card.height() as f32 * 0.485).round() as i32,
        }
        .clip(width, height);
        if title.width() < 12 || title.height() < 8 {
            return None;
        }

        card_rects.push(card);
        title_rects.push(title);
        label_centers.push((
            center_x,
            card.top + (card.height() as f32 * 0.84).round() as i32,
        ));
    }

    Some(CardDetection {
        card_rects,
        title_rects,
        label_centers,
    })
}

fn build_dark_columns(
    bgra: &[u8],
    width: i32,
    scan_top: i32,
    scan_bottom: i32,
    mode: DetectionMode,
) -> Vec<bool> {
    let scan_height = (scan_bottom - scan_top).max(1) as f32;
    let mut columns = vec![false; width.max(0) as usize];
    for x in 0..width {
        let dark_count = (scan_top..scan_bottom)
            .filter(|&y| is_tolerant_dark(pixel(bgra, width, x, y), mode))
            .count();
        columns[x as usize] = dark_count as f32 / scan_height >= COLUMN_DARK_RATIO_LIMIT;
    }
    columns
}

fn select_center_run(
    runs: &[DarkRun],
    image_width: i32,
    maximum_offset: f32,
    expected_width: f32,
) -> Option<DarkRun> {
    let center = image_width as f32 / 2.0;
    runs.iter()
        .copied()
        .filter(|run| (run.center() - center).abs() <= maximum_offset)
        .min_by(|left, right| {
            let left_score = center_run_score(*left, center, expected_width);
            let right_score = center_run_score(*right, center, expected_width);
            left_score
                .partial_cmp(&right_score)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}

fn center_run_score(run: DarkRun, image_center: f32, expected_width: f32) -> f32 {
    let offset = (run.center() - image_center).abs();
    let width_error = (run.width() as f32 - expected_width).abs();
    offset * 4.0 + width_error * 0.35
}

fn measure_card_centers(
    runs: &[DarkRun],
    center: DarkRun,
    bgra: &[u8],
    width: i32,
    height: i32,
) -> Option<[f32; 3]> {
    let mode = DetectionMode::Compatibility;
    let center_x = center.center();
    let minimum_spacing = width as f32 * COMPATIBLE_SPACING_MIN_RATIO;
    let maximum_spacing = width as f32 * COMPATIBLE_SPACING_MAX_RATIO;
    let sides: Vec<DarkRun> = runs
        .iter()
        .copied()
        .filter(|side| {
            let spacing = (side.center() - center_x).abs();
            (minimum_spacing..=maximum_spacing).contains(&spacing)
                && has_card_support(bgra, width, height, center_x, spacing, mode)
                && has_card_support(bgra, width, height, side.center(), spacing, mode)
        })
        .collect();

    // 两侧均可见时使用实测位置，一侧被遮挡时再对称补齐。
    let mut best_pair: Option<([f32; 3], f32)> = None;
    for left in sides.iter().filter(|side| side.center() < center_x) {
        for right in sides.iter().filter(|side| side.center() > center_x) {
            let left_spacing = center_x - left.center();
            let right_spacing = right.center() - center_x;
            let average_spacing = (left_spacing + right_spacing) / 2.0;
            let asymmetry = (left_spacing - right_spacing).abs() / average_spacing;
            if asymmetry > COMPATIBLE_SPACING_ASYMMETRY_LIMIT {
                continue;
            }
            let width_error = ((left.width() - center.width()).abs()
                + (right.width() - center.width()).abs()) as f32
                / (center.width() * 2) as f32;
            let score = asymmetry * 5.0 + width_error * 0.2;
            if best_pair.as_ref().is_none_or(|(_, best)| score < *best) {
                best_pair = Some(([left.center(), center_x, right.center()], score));
            }
        }
    }
    if let Some((centers, _)) = best_pair {
        return Some(centers);
    }

    let side = sides
        .iter()
        .min_by_key(|side| (side.width() - center.width()).abs())?;
    let spacing = (side.center() - center_x).abs();
    Some([center_x - spacing, center_x, center_x + spacing])
}

fn has_card_support(
    bgra: &[u8],
    width: i32,
    height: i32,
    center_x: f32,
    spacing: f32,
    mode: DetectionMode,
) -> bool {
    let scan_top = (height as f32 * CENTER_SCAN_Y_START).round() as i32;
    let scan_bottom = (height as f32 * CENTER_SCAN_Y_END).round() as i32;
    let half_width = (spacing * CARD_SUPPORT_HALF_WIDTH_TO_SPACING).round() as i32;
    let left = (center_x.round() as i32 - half_width).clamp(0, width);
    let right = (center_x.round() as i32 + half_width).clamp(0, width);
    if right <= left || scan_bottom <= scan_top {
        return false;
    }

    let scan_height = (scan_bottom - scan_top) as f32;
    let mut tolerant_pixels = 0usize;
    let mut core_pixels = 0usize;
    let mut longest_contiguous = 0usize;
    let mut current_contiguous = 0usize;
    for x in left..right {
        let mut tolerant_count = 0usize;
        for y in scan_top..scan_bottom {
            let rgb = pixel(bgra, width, x, y);
            if is_tolerant_dark(rgb, mode) {
                tolerant_count += 1;
                tolerant_pixels += 1;
            }
            if mode == DetectionMode::HighPrecision && is_core_dark(rgb) {
                core_pixels += 1;
            }
        }
        if tolerant_count as f32 / scan_height >= COLUMN_DARK_RATIO_LIMIT {
            current_contiguous += 1;
            longest_contiguous = longest_contiguous.max(current_contiguous);
        } else {
            current_contiguous = 0;
        }
    }

    let total_pixels = ((right - left) * (scan_bottom - scan_top)) as f32;
    tolerant_pixels as f32 / total_pixels >= CARD_SUPPORT_TOLERANT_RATIO
        && (mode == DetectionMode::Compatibility
            || core_pixels as f32 / total_pixels >= CARD_SUPPORT_CORE_RATIO)
        && longest_contiguous as f32 / (right - left) as f32 >= CARD_SUPPORT_CONTIGUOUS_RATIO
}

fn pixel(bgra: &[u8], width: i32, x: i32, y: i32) -> (u8, u8, u8) {
    let index = ((y * width + x) * 4) as usize;
    (bgra[index + 2], bgra[index + 1], bgra[index])
}

fn luma((red, green, blue): (u8, u8, u8)) -> f32 {
    red as f32 * 0.2126 + green as f32 * 0.7152 + blue as f32 * 0.0722
}

fn close_short_gaps(values: &mut [bool], maximum_gap: usize) {
    let mut index = 0usize;
    while index < values.len() {
        if values[index] {
            index += 1;
            continue;
        }

        let start = index;
        while index < values.len() && !values[index] {
            index += 1;
        }
        let end = index;
        if start > 0
            && end < values.len()
            && values[start - 1]
            && values[end]
            && end - start <= maximum_gap
        {
            values[start..end].fill(true);
        }
    }
}

fn contiguous_runs(columns: &[bool], minimum_width: i32, maximum_width: i32) -> Vec<DarkRun> {
    let mut result = Vec::new();
    let mut index = 0usize;

    while index < columns.len() {
        if !columns[index] {
            index += 1;
            continue;
        }
        let left = index;
        while index < columns.len() && columns[index] {
            index += 1;
        }
        let run = DarkRun {
            left: left as i32,
            right: index as i32,
        };
        if run.width() >= minimum_width && run.width() <= maximum_width {
            result.push(run);
        }
    }
    result
}

fn find_bottom_edge(
    bgra: &[u8],
    width: i32,
    height: i32,
    center_x: i32,
    card_width: i32,
) -> Option<i32> {
    let left = ((center_x as f32 - card_width as f32 * 0.34).round() as i32).max(0);
    let right = ((center_x as f32 + card_width as f32 * 0.34).round() as i32).min(width);
    let start = (height as f32 * 0.61).round() as i32;
    let end = (height as f32 * 0.73).round() as i32;
    if right <= left || end <= start {
        return None;
    }

    let expected_y = height as f32 * 0.667;
    let mut previous_mean = None;
    let mut best = None;
    for y in start..end {
        let mut bright = 0i32;
        let mut total_luma = 0.0f32;
        for x in left..right {
            let current_luma = luma(pixel(bgra, width, x, y));
            total_luma += current_luma;
            if current_luma > 125.0 {
                bright += 1;
            }
        }
        let samples = (right - left) as f32;
        let mean_luma = total_luma / samples;
        let gradient = previous_mean
            .map(|previous: f32| (mean_luma - previous).abs() / 255.0)
            .unwrap_or(0.0);
        previous_mean = Some(mean_luma);
        let proximity = 1.0 - ((y as f32 - expected_y).abs() / (height as f32 * 0.08)).min(1.0);
        let score = bright as f32 / samples * 0.78 + gradient * 0.16 + proximity * 0.06;
        if best
            .as_ref()
            .is_none_or(|(_, best_score)| score > *best_score)
        {
            best = Some((y, score));
        }
    }
    best.map(|(y, _)| y)
}

fn is_core_dark((red, green, blue): (u8, u8, u8)) -> bool {
    luma((red, green, blue)) <= CORE_DARK_LUMA_LIMIT
        && red <= CORE_DARK_RED_LIMIT
        && green <= CORE_DARK_GREEN_LIMIT
        && blue <= CORE_DARK_BLUE_LIMIT
}

fn is_tolerant_dark(rgb: (u8, u8, u8), mode: DetectionMode) -> bool {
    let (red, green, blue) = rgb;
    match mode {
        DetectionMode::HighPrecision => {
            luma(rgb) <= TOLERANT_DARK_LUMA_LIMIT
                && red <= TOLERANT_DARK_RED_LIMIT
                && green <= TOLERANT_DARK_GREEN_LIMIT
                && blue <= TOLERANT_DARK_BLUE_LIMIT
        }
        // 沿用低亮度方案的宽松通道上限，不再要求高精度方案的深色核心。
        DetectionMode::Compatibility => {
            luma(rgb) <= COMPATIBLE_DARK_LUMA_LIMIT && red < 90 && green < 100 && blue < 112
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{detect_cards, is_core_dark, is_tolerant_dark, DetectionMode};

    const MODES: [DetectionMode; 2] = [DetectionMode::HighPrecision, DetectionMode::Compatibility];

    #[test]
    fn uses_the_strict_core_threshold_before_tolerance() {
        assert!(is_core_dark((2, 24, 24)));
        assert!(is_core_dark((3, 24, 24)));
        assert!(!is_core_dark((4, 24, 24)));
        assert!(!is_core_dark((2, 25, 24)));
        assert!(!is_core_dark((2, 24, 25)));
        assert!(is_tolerant_dark((5, 30, 30), DetectionMode::HighPrecision));
        assert!(!is_tolerant_dark((6, 30, 30), DetectionMode::HighPrecision));
    }

    #[test]
    fn compatibility_uses_low_luma_instead_of_strict_rgb() {
        assert!(is_tolerant_dark((40, 40, 40), DetectionMode::Compatibility));
        assert!(is_tolerant_dark((57, 57, 57), DetectionMode::Compatibility));
        assert!(!is_tolerant_dark(
            (59, 59, 59),
            DetectionMode::Compatibility
        ));
        assert!(!is_tolerant_dark((90, 0, 0), DetectionMode::Compatibility));
        assert!(!is_tolerant_dark((0, 0, 112), DetectionMode::Compatibility));
        assert!(!is_tolerant_dark(
            (40, 40, 40),
            DetectionMode::HighPrecision
        ));
    }

    #[test]
    fn center_and_one_side_are_enough_to_confirm_the_layout() {
        for mode in MODES {
            for (left, right) in [(true, false), (false, true), (true, true)] {
                let (bgra, width, height) = synthetic_cards(true, left, right, (3, 16, 19));
                assert!(
                    detect_cards(&bgra, width, height, mode).is_some(),
                    "{mode:?}"
                );
            }
        }
    }

    #[test]
    fn high_precision_scales_card_geometry_with_viewport_height() {
        let mode = DetectionMode::HighPrecision;
        for (width, height, spacing, card_width, card_height, card_top, title_top, title_bottom) in [
            (1280, 768, 262, 228, 375, 137, 302, 329),
            (1280, 800, 273, 237, 391, 142, 314, 342),
            (1280, 960, 327, 284, 469, 171, 377, 411),
            (1360, 768, 262, 228, 375, 137, 302, 329),
            (1440, 900, 307, 267, 440, 160, 353, 385),
            (1440, 1080, 368, 320, 528, 192, 424, 462),
            (1600, 900, 307, 267, 440, 160, 353, 385),
            (1600, 1024, 349, 303, 501, 182, 402, 438),
            (1920, 1080, 368, 320, 528, 192, 424, 462),
            (2560, 1600, 545, 474, 782, 284, 628, 684),
        ] {
            let (bgra, _, _) = synthetic_layout(width, height, spacing, [true; 3], (3, 16, 19));
            let result = detect_cards(&bgra, width, height, mode)
                .unwrap_or_else(|| panic!("{mode:?}: {width}x{height}"));
            assert_eq!(result.label_centers[0].0, width / 2 - spacing);
            assert_eq!(result.label_centers[1].0, width / 2);
            assert_eq!(result.label_centers[2].0, width / 2 + spacing);
            for slot in 0..3 {
                let card = result.card_rects[slot];
                let title = result.title_rects[slot];
                assert_eq!(card.width(), card_width);
                assert_eq!(card.height(), card_height);
                assert_eq!(card.top, card_top);
                assert_eq!(title.top, title_top);
                assert_eq!(title.bottom, title_bottom);
                assert!(title.left > card.left && title.right < card.right);
                assert!(title.top > card.top && title.bottom < card.bottom);
                assert!(result.label_centers[slot].1 > title.bottom);
                assert!(result.label_centers[slot].1 < card.bottom);
            }
        }
    }

    #[test]
    fn high_precision_one_visible_side_validates_height_scaled_spacing() {
        for included in [[true, true, false], [false, true, true]] {
            let (bgra, width, height) = synthetic_layout(1600, 1000, 341, included, (3, 16, 19));
            let result = detect_cards(&bgra, width, height, DetectionMode::HighPrecision).unwrap();
            assert_eq!(result.label_centers[0].0, width / 2 - 341);
            assert_eq!(result.label_centers[2].0, width / 2 + 341);
        }
    }

    #[test]
    fn high_precision_dark_region_variations_do_not_change_geometry() {
        let (first, width, height) = synthetic_layout(1600, 1000, 333, [true; 3], (3, 16, 19));
        let (second, _, _) = synthetic_layout(width, height, 349, [true; 3], (3, 16, 19));
        let mode = DetectionMode::HighPrecision;
        let initial = detect_cards(&first, width, height, mode).unwrap();
        let changed = detect_cards(&second, width, height, mode).unwrap();
        assert_eq!(initial.label_centers[0].0, width / 2 - 341);
        assert_eq!(changed.label_centers, initial.label_centers);
        assert_eq!(changed.card_rects, initial.card_rects);
        assert_eq!(changed.title_rects, initial.title_rects);
    }

    #[test]
    fn high_precision_viewport_width_only_changes_horizontal_placement() {
        let mode = DetectionMode::HighPrecision;
        for (height, spacing, narrow_width, wide_width) in [
            (768, 262, 1280, 1360),
            (900, 307, 1440, 1600),
            (1080, 368, 1440, 2560),
        ] {
            let (narrow, _, _) =
                synthetic_layout(narrow_width, height, spacing, [true; 3], (3, 16, 19));
            let (wide, _, _) =
                synthetic_layout(wide_width, height, spacing, [true; 3], (3, 16, 19));
            let offset = (wide_width - narrow_width) / 2;
            let first = detect_cards(&narrow, narrow_width, height, mode).unwrap();
            let second = detect_cards(&wide, wide_width, height, mode).unwrap();
            for slot in 0..3 {
                let card = first.card_rects[slot];
                let title = first.title_rects[slot];
                assert_eq!(
                    second.card_rects[slot],
                    super::Rect {
                        left: card.left + offset,
                        right: card.right + offset,
                        ..card
                    }
                );
                assert_eq!(
                    second.title_rects[slot],
                    super::Rect {
                        left: title.left + offset,
                        right: title.right + offset,
                        ..title
                    }
                );
                assert_eq!(
                    second.label_centers[slot],
                    (
                        first.label_centers[slot].0 + offset,
                        first.label_centers[slot].1
                    )
                );
            }
        }
    }

    #[test]
    fn compatibility_uses_measured_spacing_and_bottom_edge() {
        for (width, height, spacing) in [(1920, 1080, 368), (2560, 1600, 546)] {
            let (bgra, _, _) = synthetic_layout(width, height, spacing, [true; 3], (40, 40, 40));
            let result = detect_cards(&bgra, width, height, DetectionMode::Compatibility).unwrap();
            let expected_width = (spacing as f32 * 0.75).round() as i32;
            let expected_height = (expected_width as f32 * 1.65).round() as i32;
            let expected_bottom = (height as f32 * (2.0 / 3.0)).round() as i32;
            assert_eq!(result.label_centers[0].0, width / 2 - spacing);
            assert_eq!(result.label_centers[1].0, width / 2);
            assert_eq!(result.label_centers[2].0, width / 2 + spacing);
            for slot in 0..3 {
                let card = result.card_rects[slot];
                assert_eq!(card.width(), expected_width / 2 * 2);
                assert_eq!(card.height(), expected_height);
                assert_eq!(card.bottom, expected_bottom);
                assert_eq!(
                    result.title_rects[slot].top,
                    card.top + (expected_height as f32 * 0.395).round() as i32
                );
                assert_eq!(
                    result.title_rects[slot].bottom,
                    card.top + (expected_height as f32 * 0.485).round() as i32
                );
            }
        }
    }

    #[test]
    fn compatibility_mirrors_the_measured_spacing_of_one_visible_side() {
        for included in [[true, true, false], [false, true, true]] {
            let (bgra, width, height) = synthetic_layout(1600, 1000, 308, included, (40, 40, 40));
            let result = detect_cards(&bgra, width, height, DetectionMode::Compatibility).unwrap();
            assert_eq!(result.label_centers[0].0, width / 2 - 308);
            assert_eq!(result.label_centers[2].0, width / 2 + 308);
        }
    }

    #[test]
    fn compatibility_remeasures_spacing_instead_of_using_the_height_model() {
        let (first, width, height) = synthetic_layout(1600, 1000, 308, [true; 3], (3, 16, 19));
        let (second, _, _) = synthetic_layout(width, height, 342, [true; 3], (3, 16, 19));
        let mode = DetectionMode::Compatibility;
        let initial = detect_cards(&first, width, height, mode).unwrap();
        let changed = detect_cards(&second, width, height, mode).unwrap();
        let restored = detect_cards(&first, width, height, mode).unwrap();
        assert_eq!(initial.label_centers[0].0, width / 2 - 308);
        assert_eq!(changed.label_centers[0].0, width / 2 - 342);
        assert!(changed.card_rects[1].height() > initial.card_rects[1].height());
        assert_eq!(restored.card_rects, initial.card_rects);
        assert_eq!(restored.title_rects, initial.title_rects);

        let high_precision =
            detect_cards(&first, width, height, DetectionMode::HighPrecision).unwrap();
        assert_eq!(high_precision.label_centers[0].0, width / 2 - 341);
        assert_ne!(initial.card_rects, high_precision.card_rects);
        assert_ne!(initial.title_rects, high_precision.title_rects);
    }

    #[test]
    fn layouts_clipped_by_the_viewport_are_rejected() {
        let (bgra, width, height) = synthetic_layout(960, 1080, 368, [true; 3], (3, 16, 19));
        for mode in MODES {
            assert!(detect_cards(&bgra, width, height, mode).is_none());
        }
    }

    #[test]
    fn center_alone_does_not_confirm_the_layout() {
        let (bgra, width, height) = synthetic_cards(true, false, false, (3, 16, 19));
        for mode in MODES {
            assert!(
                detect_cards(&bgra, width, height, mode).is_none(),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn side_cards_without_a_center_do_not_confirm_the_layout() {
        let (bgra, width, height) = synthetic_cards(false, true, true, (3, 16, 19));
        for mode in MODES {
            assert!(
                detect_cards(&bgra, width, height, mode).is_none(),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn high_precision_does_not_fall_back_to_compatibility() {
        for rgb in [(4, 16, 19), (40, 40, 40)] {
            let (bgra, width, height) = synthetic_cards(true, true, true, rgb);
            assert!(detect_cards(&bgra, width, height, DetectionMode::HighPrecision).is_none());
            assert!(detect_cards(&bgra, width, height, DetectionMode::Compatibility).is_some());
        }
    }

    #[test]
    fn four_choices_use_the_gap_at_the_center_even_with_one_highlighted_card() {
        for (width, height, pitch, y) in [
            (1268, 949, 325, 388),
            (1920, 1080, 368, 443),
            (1280, 720, 224, 301),
        ] {
            for highlight in [None, Some(0), Some(1), Some(3)] {
                let pixels = offer(width, height, 4, pitch, y, highlight);
                for mode in MODES {
                    let row = detect_cards(&pixels, width, height, mode).expect("four choices");
                    assert_eq!(row.title_rects.len(), 4);
                    for (slot, &(x, label_y)) in row.label_centers.iter().enumerate() {
                        let expected_x = width / 2 + (2 * slot as i32 - 3) * pitch / 2;
                        assert!((x - expected_x).abs() <= 2);
                        let title = row.title_rects[slot];
                        assert!((title.top + title.bottom - 2 * y).abs() <= 3);
                        assert!(label_y > y + pitch / 2 && label_y < row.card_rects[slot].bottom);
                    }
                }
            }
        }
    }

    #[test]
    fn bonus_choices_can_move_vertically_and_change_size_without_reroll_buttons() {
        for (width, height, pitch, y) in [
            (1280, 720, 206, 262),
            (1920, 1080, 368, 492),
            (3440, 1440, 466, 663),
        ] {
            let pixels = offer(width, height, 3, pitch, y, None);
            for mode in MODES {
                let row = detect_cards(&pixels, width, height, mode).expect("bonus choices");
                assert_eq!(row.title_rects.len(), 3);
                for (slot, title) in row.title_rects.iter().enumerate() {
                    assert_eq!(
                        row.label_centers[slot].0,
                        width / 2 + (slot as i32 - 1) * pitch
                    );
                    assert!((title.top + title.bottom - 2 * y).abs() <= 3);
                }
            }
        }
    }

    #[test]
    fn two_inner_cards_cannot_confirm_four_or_trigger_off_center_three() {
        let pixels = offer(1920, 1080, 2, 368, 443, None);
        for mode in MODES {
            assert!(detect_cards(&pixels, 1920, 1080, mode).is_none());
        }
    }

    // 仅模拟底色、发光遮挡、标题笔画和说明行，不依赖游戏资源或用户截图。
    fn offer(
        width: i32,
        height: i32,
        count: i32,
        pitch: i32,
        y: i32,
        highlight: Option<i32>,
    ) -> Vec<u8> {
        let mut pixels = vec![85u8; (width * height * 4) as usize];
        for slot in 0..count {
            let cx = width / 2 + (2 * slot + 1 - count) * pitch / 2;
            let half = pitch * 37 / 100;
            let color = if highlight == Some(slot) {
                [150, 140, 90, 255]
            } else {
                [19, 16, 3, 255]
            };
            for row in y - pitch / 2..y + pitch * 2 / 3 {
                for x in cx - half..cx + half {
                    let i = ((row * width + x) * 4) as usize;
                    let title =
                        (row - y).abs() <= pitch / 40 && (cx - x).abs() < pitch / 7 && x % 4 < 2;
                    let description = (row - y - pitch / 5).abs() < pitch / 60 && x % 3 == 0;
                    let pixel = if title || description {
                        [224, 238, 246, 255]
                    } else {
                        color
                    };
                    pixels[i..i + 4].copy_from_slice(&pixel);
                }
            }
        }
        pixels
    }

    #[test]
    fn uniform_backgrounds_are_not_card_layouts() {
        for shade in [0, 20, 80, 255] {
            let bgra = vec![shade; 1000 * 600 * 4];
            for mode in MODES {
                assert!(detect_cards(&bgra, 1000, 600, mode).is_none(), "{mode:?}");
            }
        }
    }

    #[test]
    fn invalid_or_small_frames_are_rejected() {
        for mode in MODES {
            assert!(detect_cards(&[], 1000, 600, mode).is_none());
            assert!(detect_cards(&[], -1, 600, mode).is_none());
            let bgra = vec![0; 640 * 480 * 4];
            assert!(detect_cards(&bgra, 640, 480, mode).is_none());
        }
    }

    #[test]
    #[ignore = "set HEX_WINRATE_TEST_IMAGE to a full game screenshot"]
    fn detects_cards_in_supplied_screenshot() {
        let path = std::env::var_os("HEX_WINRATE_TEST_IMAGE").expect("set HEX_WINRATE_TEST_IMAGE");
        let image = image::open(path).expect("read screenshot").to_rgba8();
        let (width, height) = image.dimensions();
        let mut bgra = image.into_raw();
        for pixel in bgra.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        for mode in MODES {
            let detection = detect_cards(&bgra, width as i32, height as i32, mode)
                .unwrap_or_else(|| panic!("{mode:?} failed to detect the supplied screenshot"));
            eprintln!("{mode:?}: {detection:?}");
            if let Ok(expected) = std::env::var("HEX_WINRATE_TEST_TITLES") {
                use super::super::{
                    crop_bgra_to_rgb, ocr::PpOcrRec, tighten_title_rect, AUGMENT_NAMES,
                };
                let ocr = PpOcrRec::from_embedded_model().expect("load OCR model");
                let expected: Vec<_> = expected.split('|').collect();
                assert_eq!(detection.title_rects.len(), expected.len());
                let mut actual = Vec::new();
                for rect in detection.title_rects {
                    let crop = tighten_title_rect(&bgra, width as i32, height as i32, rect)
                        .unwrap_or(rect);
                    let rgb = crop_bgra_to_rgb(&bgra, width as i32, height as i32, crop);
                    let text = ocr.recognize_rgb(&rgb).expect("recognize title");
                    eprintln!(
                        "{mode:?}: {text} {:?} {crop:?}",
                        AUGMENT_NAMES.find_known_id(&text)
                    );
                    actual.push(text);
                }
                for (text, name) in actual.iter().zip(expected) {
                    let id = AUGMENT_NAMES
                        .find_known_id(name)
                        .expect("expected title in dictionary");
                    assert_eq!(
                        AUGMENT_NAMES.find_known_id(text),
                        Some(id),
                        "{mode:?}: {text} -> {name}"
                    );
                }
            }
        }
    }

    fn synthetic_cards(
        include_center: bool,
        include_left: bool,
        include_right: bool,
        rgb: (u8, u8, u8),
    ) -> (Vec<u8>, i32, i32) {
        synthetic_layout(
            1000,
            600,
            204,
            [include_left, include_center, include_right],
            rgb,
        )
    }

    fn synthetic_layout(
        width: i32,
        height: i32,
        spacing: i32,
        included: [bool; 3],
        rgb: (u8, u8, u8),
    ) -> (Vec<u8>, i32, i32) {
        let mut bgra = vec![80u8; (width * height * 4) as usize];
        let center = width / 2;
        let core_half_width = (spacing as f32 * 0.417).round() as i32;
        let top = (height as f32 * 0.25).round() as i32;
        let bottom = (height as f32 * (2.0 / 3.0)).round() as i32;
        for (slot, card_center) in [center - spacing, center, center + spacing]
            .into_iter()
            .enumerate()
        {
            if !included[slot] {
                continue;
            }
            for y in top..bottom {
                for x in (card_center - core_half_width).max(0)
                    ..(card_center + core_half_width).min(width)
                {
                    let index = ((y * width + x) * 4) as usize;
                    bgra[index] = rgb.2;
                    bgra[index + 1] = rgb.1;
                    bgra[index + 2] = rgb.0;
                    bgra[index + 3] = 255;
                }
            }
        }
        for card_center in [center - spacing, center, center + spacing] {
            for x in
                (card_center - core_half_width).max(0)..(card_center + core_half_width).min(width)
            {
                let index = ((bottom * width + x) * 4) as usize;
                bgra[index] = 220;
                bgra[index + 1] = 220;
                bgra[index + 2] = 220;
                bgra[index + 3] = 255;
            }
        }
        (bgra, width, height)
    }
}
