//! Exercise a UI-free provider and two different Topics exports over one lease.
use fabric_ui_host::{Feed, Session};
use serde_json::{Value, json};
use std::path::Path;

fn next(feed: &Feed) -> Value {
    let packet = feed.receive().expect("missing delivery");
    assert_eq!(packet["status"], "current");
    packet
}

fn main() {
    let dir = Path::new("..");
    let session = Session::open(dir).unwrap();
    let request = |input| session.request(input).unwrap();
    let file = |name| -> Value {
        serde_json::from_slice(&std::fs::read(dir.join(name)).unwrap()).unwrap()
    };
    let sources = file("catalog.json");
    let describe = |name: &str| {
        request(json!({"op":"describe","address":sources["sources"][name]}))
            .receive()
            .unwrap()["exports"]
            .take()
    };
    let reading = describe("reading");
    let exports = reading.as_array().unwrap();
    assert!(!exports.iter().any(|e| e["name"] == "[UI]"));
    let address =
        |name: &str| exports.iter().find(|e| e["name"] == name).unwrap()["address"].clone();
    let count = request(json!({"op":"follow","address":address("count")}));
    let items = request(json!({"op":"follow","address":address("items")}));
    let before = next(&items);
    let initial = next(&count);
    let n = before["rows"].as_array().unwrap().len();
    let committed =
        request(json!({"op":"call","address":address("add"),"args":{"title":"A small planet"}}))
            .receive()
            .unwrap();
    assert_eq!(committed["status"], "committed");
    let after = next(&items);
    let total = next(&count);
    assert_eq!(after["first"], false);
    assert_eq!(after["rows"].as_array().unwrap().len(), n + 1);
    assert_ne!(total["rows"], initial["rows"]);
    assert_eq!(after["position"], total["position"]);
    assert!(
        after["rows"][n]["labels"]
            .as_object()
            .is_some_and(|f| !f.is_empty())
    );
    let abandoned = request(
        json!({"op":"call","address":address("add"),"args":{"title":"Cancelled observation"}}),
    );
    abandoned.cancel();
    assert_eq!(abandoned.receive(), None);
    let settled = next(&count);
    assert_ne!(settled["rows"], total["rows"]);
    items.cancel();
    assert_eq!(items.receive(), None);
    println!("Headless pattern delivered both changes from a single write");

    let routes = file("topics-routes.json");
    let activity = request(json!({"op":"follow","address":routes["activity"], "count":3}));
    let page = next(&activity);
    let item = &page["rows"][0]["fields"];
    let interface = describe("topics");
    let detail = interface
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "detail")
        .unwrap();
    let parameter = detail["parameters"][0]["name"].as_str().unwrap();
    let thread = request(
        json!({"op":"follow","address":routes["detail"],"args":{(parameter):{"0":item["5"],"1":0}}}),
    );
    let before = next(&thread);
    assert_eq!(before["rows"].as_array().unwrap().len(), 1);
    let title = "A native subscription";
    let posted = request(json!({"op":"call","address":routes["comment"],
        "args":{"rows":[{"0":"Native reader","1":[],"2":false,"3":title,"4":item["1"]}]}}))
    .receive()
    .unwrap();
    assert_eq!(posted["status"], "committed");
    let replies = next(&thread);
    assert!(replies["rows"].to_string().contains(title));
    let changed = next(&activity);
    assert_eq!(changed["position"], replies["position"]);
    assert!(changed["rows"][0]["fields"]["3"].as_f64().unwrap() > item["3"].as_f64().unwrap());
    let fresh = next(&request(
        json!({"op":"read","address":routes["activity"],"count":3}),
    ));
    assert_eq!(fresh["rows"], changed["rows"]);
    let studio = file("studio-routes.json");
    let denied = request(json!({"op":"call","address":studio["lock"],"args":{}}))
        .receive()
        .unwrap();
    assert_eq!(denied["status"], "refused");
    println!(
        "Topics activity, parameterized detail, reply, labeled refresh and review refusal passed"
    );
}
