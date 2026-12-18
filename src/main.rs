fn main() {
    #[cfg(target_os = "ios")]
    ra2_rs::ios_main();
    #[cfg(not(target_os = "ios"))]
    ra2_rs::desktop_main();
}
