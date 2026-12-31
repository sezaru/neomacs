//! The tab stops of a line that takes several rows are those of the whole line,
//! also when the window starts at one of its later rows.

use super::plain_rows_test::Lcg;
use super::*;

/// The column of every character of `line` if it were on one row.
fn columns(line: &str, hidden: std::ops::Range<usize>) -> Vec<i64> {
    let mut column = 0;
    line.chars()
        .enumerate()
        .map(|(index, character)| {
            let at = column;
            if !hidden.contains(&index) {
                column += match character {
                    '\t' => 8 - column % 8,
                    character => neovm_core::encoding::char_width(character) as i64,
                };
            }
            at
        })
        .collect()
}

/// A tab may go past the edge of the window, at 80 columns.
const WHOLE_CHARACTERS_TO: i64 = 480;

#[test]
fn a_window_that_starts_inside_a_line_keeps_the_tab_stops_of_the_line() {
    let (mut inside, mut tabs) = (0, 0);
    for seed in 0..24 {
        let mut rng = Lcg::new(seed);
        let gui = seed % 2 == 0;
        let words: &[&str] = if gui {
            &["a", "word", "wrapping", " ", "\t", "\t"]
        } else {
            &["a", "word", "\u{7f}", "漢字", " ", "\t", "\t"]
        };
        let mut line = String::new();
        while line.chars().count() < 420 {
            line.push_str(words[rng.below(words.len())]);
            line.push(' ');
        }
        let hidden = if seed % 3 == 0 {
            let tab = 40
                + line
                    .chars()
                    .skip(40)
                    .position(|character| character == '\t')
                    .unwrap();
            tab - 4..tab + 7
        } else {
            0..0
        };
        let column = columns(&line, hidden.clone());
        let wrap = if seed % 4 < 2 { "t" } else { "nil" };
        let scale = if gui && seed % 8 >= 4 {
            "((default :height 1.5))"
        } else {
            "nil"
        };
        let (mut eval, frame, _buffer, window) = incr_editing_frame(&line, 640, 400);
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        if gui {
            realize_test_gui_frame(&mut eval, frame);
            crate::font::metrics::test_catalog::enable_metrics(&mut engine);
        }
        eval.eval_str(&format!(
            "(progn (setq truncate-lines nil word-wrap {wrap} buffer-invisibility-spec t
                          face-remapping-alist '{scale})
                    (put-text-property {} {} 'invisible t))",
            hidden.start + 1,
            hidden.end + 1
        ))
        .unwrap();
        let (mut start, mut letter_width) = (Some(1), 0);
        // Where the characters of the second row were in the window above.
        let mut second_row = std::collections::HashMap::new();
        while let Some(from) = start {
            eval.eval_str(&format!(
                "(progn (goto-char {from}) (set-window-start nil {from}))"
            ))
            .unwrap();
            engine.layout_frame_rust(&mut eval, frame);
            let snapshot = eval
                .frame_manager()
                .get(frame)
                .unwrap()
                .redisplay_snapshot(window)
                .unwrap()
                .clone();
            let points: Vec<_> = snapshot
                .iter_points()
                .filter(|point| point.row == snapshot.rows[0].row && point.width > 0)
                .collect();
            let first = points[0].buffer_pos.as_i64() as usize - 1;
            assert_eq!(first + 1, from, "seed {seed}");
            let letter = points.iter().find(|point| {
                let index = point.buffer_pos.as_i64() as usize - 1;
                line.chars()
                    .nth(index)
                    .is_some_and(|character| character.is_ascii_lowercase())
            });
            letter_width = letter.map_or(letter_width, |letter| letter.width);
            let mut previous = None;
            for point in &points {
                let index = point.buffer_pos.as_i64() as usize - 1;
                if previous.replace(index) == Some(index) {
                    continue;
                }
                if letter_width == 0
                    || index >= column.len()
                    || point.x - points[0].x > WHOLE_CHARACTERS_TO
                {
                    continue;
                }
                // A tab that began in the row above has only its rest here.
                let continued = (line.chars().nth(first) == Some('\t'))
                    .then(|| second_row.get(&index).copied())
                    .flatten();
                assert_eq!(
                    point.x - points[0].x,
                    continued.unwrap_or((column[index] - column[first]) * letter_width),
                    "seed {seed} gui {gui} scale {scale} word-wrap {wrap} start {from}: character {index}"
                );
                tabs += usize::from(from > 1 && line.chars().nth(index) == Some('\t'));
            }
            inside += usize::from(from > 1);
            let below = snapshot.rows.get(1).map(|row| row.row);
            let mut points = snapshot
                .iter_points()
                .filter(|point| Some(point.row) == below && point.width > 0)
                .peekable();
            let left = points.peek().map_or(0, |point| point.x);
            second_row.clear();
            for point in points {
                second_row
                    .entry(point.buffer_pos.as_i64() as usize - 1)
                    .or_insert(point.x - left);
            }
            start = snapshot
                .rows
                .get(1)
                .and_then(|row| row.start_buffer_pos)
                .map(|pos| pos.as_i64() as usize)
                .filter(|&next| next > from && next < line.chars().count());
        }
    }
    assert!(inside > 60 && tabs > 200, "{inside} rows, {tabs} tabs");
}
