#[cfg(test)]
#[test]
#[ignore = "reads the interactive desktop"]
fn desktop() {
    use crate::{native, shell};
    let displays = native::screens();
    let windows = native::windows();
    println!(
        "displays={}, manageable_windows={}",
        displays.len(),
        windows.len()
    );
    for d in &displays {
        println!(
            "bounds={:?} work={:?} dpi={} primary={}",
            d.bounds, d.work, d.dpi, d.primary
        );
    }
    assert!(!displays.is_empty());
    let start = std::time::Instant::now();
    let apps = shell::installed();
    println!(
        "indexed={} lnk={} packaged={} in {:?}",
        apps.len(),
        apps.iter().filter(|v| v.path.ends_with(".lnk")).count(),
        apps.iter().filter(|v| v.path.starts_with("shell:")).count(),
        start.elapsed()
    );
    assert!(!apps.is_empty());
    let mut extracted = 0;
    for v in &windows {
        let icon = shell::icon(&v.app.path);
        if icon.is_some() {
            extracted += 1;
        }
    }
    println!("extracted_icons={extracted}");
    if !windows.is_empty() {
        assert!(extracted > 0);
    }
}
