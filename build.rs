fn main() {
    slint_build::compile("ui/app.slint").expect("compile ui/app.slint");

    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/lightshot.ico");
        res.compile().expect("compile Windows resources");
    }
}
