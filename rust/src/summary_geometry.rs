/// Summary-card drawing magnification and available screen width for its copy.
pub fn metrics(width: f32, height: f32, zoom: f32) -> Option<(f32, f32)> {
    if !(width.is_finite()
        && height.is_finite()
        && width >= 0.0
        && height >= 0.0
        && zoom > 0.0
        && zoom < 0.5)
    {
        return None;
    }
    let max_scale = 2.5_f32
        .min(0.55_f32.max((width - 44.0) / 310.0))
        .min(0.55_f32.max((height - 32.0) / 136.0));
    let max_scale = (max_scale * 1000.0).round() / 1000.0;
    let scene = 2.5_f32.min(1.0_f32.max(0.5 / zoom));
    let k = scene.min(max_scale);
    Some((
        zoom * k,
        (0.0_f32).max((width - 44.0) * zoom - 84.0 * zoom * k),
    ))
}

#[cfg(test)]
mod tests {
    use super::metrics;
    #[test]
    fn card_geometry() {
        let (mag, copy) = metrics(700.0, 300.0, 0.25).unwrap();
        assert!((mag - 0.49275).abs() < 0.0001 && (copy - 122.609).abs() < 0.001);
        let (mag, copy) = metrics(420.0, 200.0, 0.25).unwrap();
        assert!((mag - 0.30325).abs() < 0.0001 && (copy - 68.527).abs() < 0.001);
        let (mag, copy) = metrics(100.0, 100.0, 0.4).unwrap();
        assert!((mag - 0.22).abs() < 0.0001 && (copy - 3.92).abs() < 0.001);
        assert!(metrics(700.0, 300.0, 0.5).is_none());
        for (w, h, z) in [
            (-1.0, 100.0, 0.2),
            (100.0, f32::NAN, 0.2),
            (100.0, 100.0, f32::INFINITY),
            (100.0, 100.0, f32::NAN),
            (f32::INFINITY, 100.0, 0.2),
            (100.0, 100.0, 0.0),
        ] {
            assert!(metrics(w, h, z).is_none());
        }
    }
}
