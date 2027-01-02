//! Presses on a page with pictures.

use super::{given_inputs::Made, looked_up_values::with_instances, *};

const PAGE: &str = r#"
import {
  type BlobRef, type Default, handler, pattern, type PatternState, UI,
} from "@commonfabric/pattern-language";
interface Photo { name: string; picture: BlobRef }
interface State { photos: Default<Photo[], []>; cover?: BlobRef }
type Picked = { files: { file: BlobRef; name: string }[] };
const add = handler<Picked, State>(({ files }, s) => {
  for (const { file, name } of files) s.photos.push({ name, picture: file });
});
const choose = handler<{ photo: Photo }, State>(({ photo }, s) => { s.cover = photo.picture; });
const drop = handler<{ photo: Photo }, State>(({ photo }, s) => { s.photos.remove(photo); });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <cf-file oncf-files={add(s)} /><b>{s.photos.length}</b>
  {s.cover !== undefined && <img src={s.cover} alt="Cover" />}
  {s.photos.map((photo) => <section><p>{photo.name}</p><img src={photo.picture} alt="Photo" />
    <button onClick={() => choose(s)({ photo })}>Choose</button>
    <button onClick={() => drop(s)({ photo })}>Drop</button></section>)}
</main> }));"#;

/// The names of the photos, and whether each picture of the page has its bytes.
fn shown(view: &View) -> (Vec<String>, Vec<(&str, bool)>) {
    let pictures = view.all("img").map(|picture| {
        let source = picture.attributes.get("src");
        let loaded = source.is_some_and(|source| source.starts_with("blob:"));
        (picture.attributes["alt"].as_str(), loaded)
    });
    (texts(view, "p"), pictures.collect())
}

#[tokio::test]
async fn a_press_shows_a_picture_that_the_page_has_at_once() {
    let pages = [
        Harness::everyone_writes(compile(PAGE), &[1, 2]).await,
        Made::of(PAGE, &[]).await.app,
        Made::of(&with_instances(PAGE), &[]).await.app,
    ];
    for (kind, mut app) in pages.into_iter().enumerate() {
        let added = app
            .pick(0, &[("tea.png", "green"), ("jam.png", "red")])
            .await;
        let names = ["tea.png", "jam.png"].map(String::from);
        let (photo, cover) = (("Photo", true), ("Cover", true));
        app.settle(added).await;
        for person in [0, 1] {
            assert_eq!(app.transfer(person).await, [200, 200], "{kind}");
            assert_eq!(shown(app.view(person)), (names.to_vec(), vec![photo; 2]));
        }

        let chosen = app.submit(0, click("Choose").nth(1));
        assert!(chosen.predicted.all("img").count() == 3, "{kind}");
        assert_eq!(app.transfer(0).await, [200], "{kind}");
        assert_eq!(shown(app.view(0)).1, [cover, photo, photo], "{kind}");
        app.settle(chosen).await;
        assert_eq!(shown(app.view(0)).1, [cover, photo, photo], "{kind}");

        let dropped = app.submit(0, click("Drop").nth(0));
        let left = (vec![names[1].clone()], vec![cover, photo]);
        assert_eq!(shown(&dropped.predicted), left, "{kind}");
        app.settle(dropped).await;
        assert_eq!(app.transfer(1).await, [200], "{kind}");
        for person in [0, 1] {
            assert_eq!(shown(app.view(person)), left, "{kind} {person}");
            assert!(app.transfer(person).await.is_empty(), "{kind} {person}");
        }
        app.shutdown().await;
    }
}
