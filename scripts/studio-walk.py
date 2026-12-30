from pathlib import Path
import sys
src = Path(sys.argv[1])
# The live tempo control has two hit targets, each expanded 4 pt horizontally.
walk = src / "crates/rustify/src/lab/walk.rs"
text = walk.read_text()
begin = text.index("async fn spotify_bar_tempo()")
end = text.index("\n}", begin)
test = text[begin:end]
test = test.replace('let tempo_a = node(&label);', '''let bpm = node(&format!("{:.0} BPM", tempo.bpm));
        let key = node(&format!("{} {}", tr("Key"), tempo.key));
        assert_eq!(bpm.is_some(), fits, "{tag} BPM target: {bpm:?}");
        assert_eq!(key.is_some(), fits, "{tag} key target: {key:?}");
        let tempo_a = bpm.zip(key).map(|(a,b)| {
            assert!(a.bottom() <= b.top() + 0.1);
            Rect {
                min: vec2(a.left().min(b.left()) + 4., a.top()),
                max: vec2(a.right().max(b.right()) - 4., b.bottom()),
            }
        });''')
test = test.replace('(tempo_a.left() - title_a.right() - 16.).abs() < 1.', 'tempo_a.left() - title_a.right() >= 15. && tempo_a.left() - title_a.right() <= 28.')
test = test.replace('w.save(&format!("sp-bar-{tag}"));', '''w.save(&format!("sp-bar-{tag}"));
        w.press(bpm.unwrap().center());
        w.frames(2);
        assert!(w.host.ctx.popup_open(Desk::tempo_menu_id()), "{tag} open BPM controls");''')
test = test.replace('n.label != label || !in_bar(&n)', '(!n.label.ends_with(" BPM") && n.label != label && n.label != format!("{} {}", tr("Key"), tempo.key)) || !in_bar(&n)')
walk.write_text(text[:begin] + test + text[end:])
