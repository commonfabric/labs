"""Adds a test that measures many editors of one text to the server's tests."""

path = "server/src/directory/routing.rs"
source = open(path).read()
before = "    #[test]\n    fn a_page_without_an_editor_opens_the_editor_of_an_instance_on_it()"
assert source.count(before) == 1
test = '''    #[test]
    fn measure_many_editors_of_one_text() -> HostResult<()> {
        use std::time::Instant;
        let source = conditional_editor("<cf-code-editor $value={s.a}/>", "Private", true);
        with_editor_page(&source, |shared, turn, [(owner, inbox), _], page| {
            let root = crate::http::root_view(&page.plan.plan).unwrap().0;
            let first = placed_editors(turn.id, &page, 1)[1].clone();
            for (id, n) in [(60, 1), (61, 100), (62, 250), (63, 1000)] {
                open_view(shared, turn, owner, inbox, page.instance, root, n)?;
                let start = Instant::now();
                let (mut messages, mut last) = (0, start.elapsed());
                for mount in 0..n {
                    let one = Instant::now();
                    for action in [Action::Snapshot, Action::Join] {
                        let mut editor = first.clone();
                        editor.sub_id = n;
                        editor.at.as_mut().unwrap().mount = mount;
                        shared.serve(
                            &mut turn.slot,
                            owner,
                            Request::Editor(Control { editor, action }),
                            Default::default(),
                            Default::default(),
                            Default::default(),
                            &mut false,
                        )?;
                        while inbox.try_recv().is_ok() {
                            messages += 1;
                        }
                    }
                    last = one.elapsed();
                }
                let opened = start.elapsed();
                if n == 1000 {
                    eprintln!("== {n} editors: all open after {opened:?}, the last one took {last:?}");
                    break;
                }
                let start = Instant::now();
                fill_editor(shared, turn, owner, inbox, &page, id, &format!("text {id}"))?;
                let written = start.elapsed();
                while inbox.try_recv().is_ok() {}
                eprintln!(
                    "== {n} editors: all open after {opened:?} with {messages} messages, \\
                     the last one took {last:?}, one write took {written:?}"
                );
                close_view(shared, turn, owner, inbox, n)?;
            }
            Ok(())
        })
    }

'''
open(path, "w").write(source.replace(before, test + before))
