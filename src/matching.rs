//! Deciding which watches a listing belongs to.
//!
//! A listing is only ever fetched because a watch asked for its make and
//! model, so make and model match by construction. What is left to decide is
//! whether the listing passes the watch's limits (year, price, mileage), and
//! how watches are grouped so that each site search runs only once.

use std::collections::BTreeMap;

use crate::catalog::Catalog;
use crate::domain::{Listing, SourceKind};
use crate::sources::Target;
use crate::store::{Filters, Watch};

/// One search on one site, with every watch waiting for its results.
#[derive(Debug, Clone)]
pub struct Search {
    pub source: SourceKind,
    /// The make and model in the site's own spelling.
    pub target: Target,
    /// `Toyota Supra`, for logs and status messages.
    pub label: String,
    pub watches: Vec<Watch>,
}

impl Search {
    /// Identifies this search in the database, so the scanner can tell its
    /// first run from later ones.
    #[must_use]
    pub fn key(&self) -> String {
        format!("{}|{}|{}", self.source.key(), self.target.make, self.target.model)
    }
}

/// Groups enabled watches into one search per site and model.
///
/// A watch is searched on every given site that knows its model. Watches that
/// are paused, or whose model no site can search, produce no search.
#[must_use]
pub fn plan(watches: &[Watch], sources: &[SourceKind], catalog: &Catalog) -> Vec<Search> {
    let mut groups: BTreeMap<(SourceKind, String, String), Search> = BTreeMap::new();
    for watch in watches.iter().filter(|watch| watch.enabled) {
        let Some((make, model)) = catalog.model(&watch.make_id, &watch.model_id) else {
            tracing::warn!(watch = watch.id, "watch refers to a model that is no longer in the catalogue");
            continue;
        };
        for source in sources {
            let (Some(make_id), Some(model_id)) = (make.source_id(source.key()), model.source_id(source.key()))
            else {
                continue;
            };
            groups
                .entry((*source, make_id.to_string(), model_id.to_string()))
                .or_insert_with(|| Search {
                    source: *source,
                    target: Target {
                        make: make_id.to_string(),
                        model: model_id.to_string(),
                    },
                    label: format!("{} {}", make.name, model.name),
                    watches: Vec::new(),
                })
                .watches
                .push(watch.clone());
        }
    }
    groups.into_values().collect()
}

/// Whether a listing passes a watch's limits.
#[must_use]
pub fn passes(listing: &Listing, filters: &Filters) -> bool {
    let Filters { min_year, max_year, max_price_jpy, max_mileage_km } = *filters;
    let year_ok = |year: i16| min_year.is_none_or(|min| year >= min) && max_year.is_none_or(|max| year <= max);
    match (listing.year, min_year, max_year) {
        // A limit on the year rules out listings without a year.
        (None, None, None) => {}
        (Some(year), _, _) if year_ok(year) => {}
        _ => return false,
    }
    if let Some(max) = max_price_jpy {
        match &listing.price {
            // A price in another currency cannot be compared with a yen limit.
            Some(price) if price.currency.is_yen() && price.amount <= max => {}
            _ => return false,
        }
    }
    if let Some(max) = max_mileage_km {
        if !listing.mileage_km.is_some_and(|mileage| mileage <= max) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Currency, Price};
    use chrono::Utc;

    fn catalog() -> Catalog {
        Catalog::from_toml(
            r#"
[[make]]
id = "toyota"
name = "Toyota"
source_ids = { goo_net = "TOYOTA", car_sensor = "TO" }

[[make.model]]
id = "supra"
name = "Supra"
source_ids = { goo_net = "SUPRA", car_sensor = "S086" }

[[make.model]]
id = "trd-86"
name = "TRD 86"
source_ids = { goo_net = "TRD_86" }
"#,
        )
        .unwrap()
    }

    fn watch(id: i64, make_id: &str, model_id: &str, enabled: bool) -> Watch {
        Watch {
            id,
            guild_id: 1,
            make_id: make_id.into(),
            model_id: model_id.into(),
            make_name: "Toyota".into(),
            model_name: "Supra".into(),
            role_id: None,
            message: None,
            filters: Filters::default(),
            enabled,
            created_by: 1,
            created_at: Utc::now(),
            last_match_at: None,
            match_count: 0,
        }
    }

    #[test]
    fn watches_for_the_same_model_share_one_search_per_site() {
        let searches = plan(
            &[
                watch(1, "toyota", "supra", true),
                watch(2, "toyota", "supra", true),
                watch(3, "toyota", "trd-86", true),
                watch(4, "toyota", "supra", false),
            ],
            &[SourceKind::CarSensor, SourceKind::GooNet],
            &catalog(),
        );
        let mut summary: Vec<String> = searches
            .iter()
            .map(|search| format!("{:?} {:?} -> {:?}", search.source, search.target, search.watches.iter().map(|watch| watch.id).collect::<Vec<_>>()))
            .collect();
        summary.sort();
        assert_eq!(
            summary,
            [
                "CarSensor Target { make: \"TO\", model: \"S086\" } -> [1, 2]".to_string(),
                "GooNet Target { make: \"TOYOTA\", model: \"SUPRA\" } -> [1, 2]".to_string(),
                "GooNet Target { make: \"TOYOTA\", model: \"TRD_86\" } -> [3]".to_string(),
            ]
        );
        assert_eq!(
            searches[0].key(),
            format!("{}|{}|{}", searches[0].source.key(), searches[0].target.make, searches[0].target.model)
        );
    }

    #[test]
    fn searches_only_run_on_sites_that_know_the_model() {
        let searches = plan(&[watch(3, "toyota", "trd-86", true)], &[SourceKind::CarSensor], &catalog());
        assert!(searches.is_empty());
        let searches = plan(&[watch(9, "toyota", "gone", true)], &[SourceKind::GooNet], &catalog());
        assert!(searches.is_empty());
    }

    fn listing(year: Option<i16>, price: Option<u64>, mileage: Option<u32>) -> Listing {
        Listing {
            source: SourceKind::CarSensor,
            id: "x".into(),
            url: String::new(),
            title: String::new(),
            make: None,
            model: None,
            year,
            mileage_km: mileage,
            price: price.map(|amount| Price { amount, currency: Currency::Jpy }),
            grade: None,
            ends_at: None,
            listed_at: None,
            location: None,
            image_url: None,
            extra: Vec::new(),
        }
    }

    #[test]
    fn limits_are_applied_and_unknown_values_fail_closed() {
        let filters = Filters { min_year: Some(1993), max_year: Some(2002), max_price_jpy: Some(4_000_000), max_mileage_km: Some(100_000) };
        assert!(passes(&listing(Some(1998), Some(2_000_000), Some(64_000)), &filters));
        assert!(!passes(&listing(Some(2003), Some(2_000_000), Some(64_000)), &filters));
        assert!(!passes(&listing(Some(1998), Some(5_000_000), Some(64_000)), &filters));
        assert!(!passes(&listing(Some(1998), Some(2_000_000), Some(120_000)), &filters));
        // A listing the site shows without a year or mileage cannot satisfy a limit on it.
        assert!(!passes(&listing(None, Some(2_000_000), Some(64_000)), &filters));
        assert!(!passes(&listing(Some(1998), Some(2_000_000), None), &filters));
        assert!(!passes(&listing(Some(1998), None, Some(64_000)), &filters));
    }

    #[test]
    fn without_limits_everything_passes() {
        assert!(passes(&listing(None, None, None), &Filters::default()));
    }

    #[test]
    fn a_yen_limit_does_not_accept_a_dollar_price() {
        let filters = Filters { max_price_jpy: Some(100_000), ..Filters::default() };
        let mut dollars = listing(Some(1998), None, None);
        dollars.price = Some(Price { amount: 50_000, currency: Currency::Usd });
        assert!(!passes(&dollars, &filters));
    }

    #[test]
    fn a_year_limit_rules_out_listings_without_a_year() {
        let filters = Filters { min_year: Some(1990), ..Filters::default() };
        assert!(!passes(&listing(None, None, None), &filters));
        assert!(passes(&listing(Some(1991), None, None), &filters));
    }
}
