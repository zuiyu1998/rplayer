//! 时间基（`Rational`）与 `Duration` 互转。

use std::time::Duration;

use ffmpeg_next::Rational;

/// 将某个流时间基下的 PTS 转成媒体时间。
pub fn pts_to_duration(pts: i64, tb: Rational) -> Duration {
    let den = tb.denominator();
    if pts <= 0 || den <= 0 || tb.numerator() <= 0 {
        return Duration::ZERO;
    }
    let secs = pts as f64 * tb.numerator() as f64 / den as f64;
    if secs <= 0.0 {
        Duration::ZERO
    } else {
        Duration::from_secs_f64(secs)
    }
}

/// 媒体时间转成指定时间基下的 PTS（四舍五入）。
pub fn duration_to_pts(time: Duration, tb: Rational) -> i64 {
    let den = tb.denominator();
    if den <= 0 || tb.numerator() <= 0 {
        return 0;
    }
    let scale = den as f64 / tb.numerator() as f64;
    (time.as_secs_f64() * scale).round() as i64
}

/// `AV_TIME_BASE`（微秒）时间戳转 `Duration`。
pub fn micros_to_duration(micros: i64) -> Duration {
    if micros <= 0 {
        Duration::ZERO
    } else {
        Duration::from_micros(micros as u64)
    }
}

/// 帧率（如 30000/1001）转浮点。
pub fn rational_to_f64(value: Rational) -> Option<f64> {
    if value.denominator() <= 0 || value.numerator() <= 0 {
        None
    } else {
        Some(value.numerator() as f64 / value.denominator() as f64)
    }
}

/// 把时长格式化为 `mm:ss` 或 `h:mm:ss`。
pub fn format_duration(value: Duration) -> String {
    let total = value.as_secs();
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ffmpeg_next::Rational;

    #[test]
    fn pts_conversion_at_30fps() {
        assert_eq!(pts_to_duration(30, Rational(1, 30)), Duration::from_secs(1));
        assert_eq!(
            pts_to_duration(15, Rational(1, 30)),
            Duration::from_millis(500)
        );
    }

    #[test]
    fn negative_pts_is_zero() {
        assert_eq!(pts_to_duration(-5, Rational(1, 30)), Duration::ZERO);
    }

    #[test]
    fn fps_conversion() {
        let fps = rational_to_f64(Rational(30000, 1001)).unwrap();
        assert!((fps - 29.97).abs() < 0.01);
        assert!(rational_to_f64(Rational(0, 1)).is_none());
    }

    #[test]
    fn duration_formatting() {
        assert_eq!(format_duration(Duration::from_secs(5)), "00:05");
        assert_eq!(format_duration(Duration::from_secs(65)), "01:05");
        assert_eq!(format_duration(Duration::from_secs(3661)), "1:01:01");
    }
}
