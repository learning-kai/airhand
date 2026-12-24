unsafe extern "C" {
    fn yunshu_text_input_focused() -> bool;
}

pub fn is_text_input_focused() -> bool {
    unsafe { yunshu_text_input_focused() }
}
