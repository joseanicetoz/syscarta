//! The program carries its icon, for its window and for its file.

use eframe::icon_data::from_png_bytes;

#[test]
fn the_window_icon_can_be_read() {
    let icon = from_png_bytes(include_bytes!("../assets/icon/icon.png")).unwrap();
    assert_eq!((icon.width, icon.height), (256, 256));
    assert_eq!(icon.rgba[3], 0, "the corner is clear");
}

#[test]
#[cfg(windows)]
fn the_program_file_has_an_icon() {
    let ico = include_bytes!("../assets/icon/icon.ico");
    let number = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap()) as usize;
    // The first image listed is the smallest, and is used nowhere else.
    let (length, start) = (number(14), number(18));
    let image = &ico[start..start + length];
    let program = std::fs::read(env!("CARGO_BIN_EXE_syscarta")).unwrap();
    assert!(program.windows(length).any(|part| part == image));
}
