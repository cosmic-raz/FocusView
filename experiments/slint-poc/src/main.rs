//! Minimal native proof of concept for alternative declarative Windows UI.
//! Compare against the egui viewer; no claim of image rendering parity.
slint::slint! {
    export component FocusSlintShell inherits Window {
        title: "FOCUSVIEW / SLINT POC";
        width: 1050px;
        height: 560px;
        background: #070707;

        VerticalLayout {
            spacing: 0px;
            Rectangle {
                height: 48px;
                background: #121212;
                HorizontalLayout {
                    padding-left: 16px;
                    spacing: 8px;
                    Text { text: "FOCUSVIEW"; color: #f5f5dc; font-size: 18px; vertical-alignment: center; font-weight: 700; }
                    Text { text: "/ SLINT POC"; color: #f5551a; font-size: 12px; vertical-alignment: center; }
                }
            }
            Rectangle {
                background: #070707;
                Text {
                    text: "THE IMAGE IS THE INTERFACE";
                    color: #99978d;
                    font-size: 18px;
                    horizontal-alignment: center;
                    vertical-alignment: center;
                }
            }
            Rectangle {
                height: 54px;
                background: #121212;
                Text {
                    text: "PREV  /  NEXT     FIT   /   ZOOM     EXPLORER  /  INFO";
                    color: #f5f5dc;
                    font-size: 13px;
                    horizontal-alignment: center;
                    vertical-alignment: center;
                }
            }
        }
    }
}

fn main() -> Result<(), slint::PlatformError> {
    FocusSlintShell::new()?.run()
}
