//! Rebuilds the test fixtures in `tests/fixtures/` from pages saved from the
//! sites.
//!
//! Fixtures are trimmed copies of real pages: only the parts the adapters read
//! are kept, so the repository stays small while the tests still run against
//! real markup. Run this only when you have fresh captures (see
//! `tests/fixtures/README.md`):
//!
//! ```text
//! JDM_RADAR_CAPTURE_DIR=<folder with the captures> cargo test --test capture_fixtures -- --ignored
//! ```

use std::path::{Path, PathBuf};

use jdm_auction_radar::sources::decode_page_data;
use jdm_auction_radar::sources::js_string::typed_objects;
use regex_lite::Regex;
use scraper::{Html, Selector};

const MANIFEST_DIR: &str = env!("CARGO_MANIFEST_DIR");

fn fixtures() -> PathBuf {
    Path::new(MANIFEST_DIR).join("tests").join("fixtures")
}

fn capture(name: &str) -> String {
    let dir = std::env::var("JDM_RADAR_CAPTURE_DIR").expect("set JDM_RADAR_CAPTURE_DIR");
    std::fs::read_to_string(Path::new(&dir).join(name))
        .unwrap_or_else(|err| panic!("read capture {name}: {err}"))
}

fn write(relative: &str, contents: &str) {
    let path = fixtures().join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, contents).unwrap();
    println!("{} ({} KB)", path.display(), contents.len() / 1024);
}

/// The part of `text` from `start` (an opening tag) to the matching closing
/// tag, counting nested tags of the same name.
fn balanced<'a>(text: &'a str, start: usize, tag: &str) -> Option<&'a str> {
    let opening = format!("<{tag}");
    let closing = format!("</{tag}>");
    let mut depth = 0usize;
    let mut cursor = start;
    loop {
        let next_open = text[cursor..].find(&opening).map(|at| cursor + at);
        let next_close = text[cursor..].find(&closing).map(|at| cursor + at);
        match (next_open, next_close) {
            (_, None) => return None,
            (Some(open), Some(close)) if open < close => {
                depth += 1;
                cursor = open + opening.len();
            }
            (_, Some(close)) => {
                depth = depth.checked_sub(1)?;
                cursor = close + closing.len();
                if depth == 0 {
                    return Some(&text[start..cursor]);
                }
            }
        }
    }
}

fn every_element(text: &str, opening: &str, tag: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(opening) {
        let Some(element) = balanced(rest, at, tag) else {
            break;
        };
        found.push(element.to_string());
        rest = &rest[at + element.len()..];
    }
    found
}

#[test]
#[ignore = "needs saved pages from the sites; see tests/fixtures/README.md"]
fn goo_net_list_keeps_the_heading_and_the_first_listings() {
    let original = capture("goo_net_list.html");
    let list_start = original
        .find("<ul class=\"list-listview\">")
        .expect("result list");
    let list = balanced(&original, list_start, "ul").expect("closed list");
    let items: Vec<String> = every_element(list, "<li>", "li")
        .into_iter()
        .take(6)
        .collect();
    assert_eq!(items.len(), 6);
    let heading_start = original.find("<h1 class=\"title-page\">").expect("heading");
    let head = &original[heading_start..list_start];
    assert!(
        head.contains("Showing"),
        "the result count sits between heading and list"
    );
    write(
        "goo_net/supra_page1.html",
        &format!(
            "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
             <title>Used TOYOTA SUPRA for sale</title>\n</head>\n<body>\n{head}\
             <ul class=\"list-listview\">\n{}\n</ul>\n</body>\n</html>\n",
            items.join("\n")
        ),
    );
}

#[test]
#[ignore = "needs saved pages from the sites; see tests/fixtures/README.md"]
fn goo_net_models_keeps_every_model_entry() {
    let original = capture("goo_net_models.html");
    let items: Vec<String> = original
        .match_indices("<input name=\"car_cd[]\"")
        .map(|(at, _)| {
            let list_start = original[..at].rfind("<li>").expect("item around the input");
            balanced(&original, list_start, "li")
                .expect("closed item")
                .to_string()
        })
        .collect();
    assert!(items.len() > 200, "got {} model entries", items.len());
    write(
        "goo_net/toyota_models.html",
        &format!(
            "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n</head>\n<body>\n\
             <div class=\"wcm searchMakerList\">\n<ul class=\"clearfix\">\n{}\n</ul>\n</div>\n</body>\n</html>\n",
            items.join("\n")
        ),
    );
}

#[test]
#[ignore = "needs saved pages from the sites; see tests/fixtures/README.md"]
fn car_sensor_list_keeps_the_description_and_the_first_cassettes() {
    let original = capture("car_sensor_list.html");
    let description = Regex::new(r#"<meta name="description" content="[^"]*">"#)
        .unwrap()
        .find(&original)
        .expect("description with the listing count")
        .as_str()
        .to_string();
    let cassettes: Vec<String> = every_element(
        &original,
        "<div class=\"cassette js_listTableCassette\"",
        "div",
    )
    .into_iter()
    .take(3)
    .collect();
    assert_eq!(cassettes.len(), 3);
    write(
        "car_sensor/supra_newest.html",
        &format!(
            "<!DOCTYPE html>\n<html lang=\"ja\">\n<head>\n<meta charset=\"utf-8\">\n{description}\n</head>\n<body>\n\
             <div class=\"cassetteWrap js-mainCassette\">\n{}\n</div>\n</body>\n</html>\n",
            cassettes.join("\n")
        ),
    );
}

#[test]
#[ignore = "needs saved pages from the sites; see tests/fixtures/README.md"]
fn car_sensor_models_is_copied_as_is() {
    let original = capture("car_sensor_models.html");
    write("car_sensor/toyota_series.html", &original);
}

#[test]
#[ignore = "needs saved pages from the sites; see tests/fixtures/README.md"]
fn car_from_japan_pages_keep_a_few_real_records() {
    let total_pattern = Regex::new(r#""totalCount":(\d+)"#).unwrap();

    let list = capture("car_from_japan_list.html");
    let decoded = decode_page_data(&list).expect("the page embeds its data");
    let mut records: Vec<String> = Vec::new();
    for record in typed_objects(&decoded, "CarSchema") {
        let id = Regex::new(r#""id":"([0-9a-f]+)""#)
            .unwrap()
            .captures(&record)
            .and_then(|groups| groups.get(1))
            .map(|group| group.as_str().to_string())
            .expect("record id");
        if !records
            .iter()
            .any(|kept: &String| kept.contains(&format!("\"id\":\"{id}\"")))
        {
            records.push(record);
        }
        if records.len() == 3 {
            break;
        }
    }
    assert_eq!(records.len(), 3);
    let total = total_pattern
        .captures(&decoded)
        .and_then(|groups| groups.get(1))
        .map(|group| group.as_str().to_string())
        .expect("result count");
    let first_preview = Regex::new(r#""imagePreview":\{"filename":"([^"]+)""#)
        .unwrap()
        .captures(&records[0])
        .and_then(|groups| groups.get(1))
        .map(|group| group.as_str().to_string());
    let card_image = first_preview.and_then(|filename| {
        Regex::new(&format!(
            r#"<img[^>]*src="(//static\.carfromjapan\.com/[^"]*{}[^"]*)""#,
            regex_lite::escape(&filename)
        ))
        .unwrap()
        .captures(&list)
        .and_then(|groups| groups.get(0).map(|whole| whole.as_str().to_string()))
    });
    let payload = format!(
        "0:{{\"cars\":[{}],\"totalCount\":{total},\"totalPage\":6,\"currentPage\":0,\"__typename\":\"CarListResultSchema\"}}",
        records.join(",")
    );
    let script = format!(
        "<script>self.__next_f.push([1,{}])</script>",
        serde_json::to_string(&payload).unwrap()
    );
    write(
        "car_from_japan/supra_newest.html",
        &format!(
            "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\"></head>\n<body>\n{}\n{script}\n</body>\n</html>\n",
            card_image.unwrap_or_default()
        ),
    );
    for record in &records {
        println!("  kept record: {}", &record[..record.len().min(220)]);
    }

    let models = capture("car_from_japan_models.html");
    let decoded = decode_page_data(&models).expect("the make page embeds its data");
    let mut kept: Vec<String> = Vec::new();
    for record in typed_objects(&decoded, "ModelSchema") {
        let Some(key) = Regex::new(r#""key":"([a-z0-9-]+)""#)
            .unwrap()
            .captures(&record)
            .and_then(|groups| groups.get(1))
            .map(|group| group.as_str().to_string())
        else {
            println!("  skipped a record without a usable key");
            continue;
        };
        if kept
            .iter()
            .any(|seen: &String| seen.contains(&format!("\"key\":\"{key}\"")))
        {
            continue;
        }
        kept.push(record);
    }
    println!("  kept {} models", kept.len());
    let payload = kept.join("\n");
    write(
        "car_from_japan/toyota_models.html",
        &format!(
            "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\"></head>\n<body>\n\
             <script>self.__next_f.push([1,{}])</script>\n</body>\n</html>\n",
            serde_json::to_string(&payload).unwrap()
        ),
    );
}

#[test]
#[ignore = "needs saved pages from the sites; see tests/fixtures/README.md"]
fn yahoo_keeps_the_first_auctions_of_the_result_list() {
    let original = capture("yahoo_list.html");
    let doc = Html::parse_document(&original);
    let script = doc
        .select(&Selector::parse("script#__NEXT_DATA__").unwrap())
        .next()
        .expect("embedded results");
    let mut json: serde_json::Value =
        serde_json::from_str(&script.text().collect::<String>()).expect("valid JSON");
    let listing = json
        .pointer_mut("/props/pageProps/initialState/search/items/listing")
        .expect("listing node");
    let items = listing["items"].as_array().expect("items");
    println!(
        "  {} auctions in the capture, {} total",
        items.len(),
        listing["totalResultsAvailable"]
    );
    let listing = listing.as_object_mut().expect("listing object");
    let items = listing
        .get_mut("items")
        .expect("items")
        .as_array_mut()
        .expect("items");
    items.truncate(3);
    for item in items {
        println!(
            "  kept auction {} ({} bids): {}",
            item["auctionId"], item["bidCount"], item["title"]
        );
    }
    write(
        "yahoo_auctions/supra_newest.html",
        &format!(
            "<!DOCTYPE html>\n<html lang=\"ja\">\n<head>\n<meta charset=\"utf-8\">\n</head>\n<body>\n\
             <script id=\"__NEXT_DATA__\" type=\"application/json\">{}</script>\n</body>\n</html>\n",
            serde_json::to_string(&json).unwrap()
        ),
    );
}

#[test]
fn the_balanced_slice_helper_handles_nesting() {
    let text = "<ul><li><ul><li>a</li></ul></li><li>b</li></ul> tail";
    let list = balanced(text, 0, "ul").unwrap();
    assert_eq!(list, "<ul><li><ul><li>a</li></ul></li><li>b</li></ul>");
    let items = every_element(list, "<li>", "li");
    assert_eq!(items.len(), 2);
    assert_eq!(balanced("<div><p>x", 0, "div"), None);
    let _ = fixtures();
}
