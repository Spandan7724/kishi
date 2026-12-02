fn main() {
    // Windows: link the Visual C++ runtime statically, so kishi.exe runs on a clean
    // Windows without the Visual C++ Redistributable. No effect on other targets.
    static_vcruntime::metabuild();
}
