//! Contains the log of live price lookups that the app keeps for problem reports.
//!
//! A [`LiveQuoteLogEntry`] stores the request, the [`LiveQuoteOutcome`] and the raw answer of the
//! booking site, so that a problem report shows where a live price came from or why a ticket has
//! none. [`log_lookup`] adds an entry and limits the length of the log.
//!
//! The module makes no lookups itself. This way the shared state of the app can contain the log,
//! and the code that makes the lookups can use the shared state.

use btt_model::{LiveQuoteRequest, Price, SimilarTrip};
use serde::Serialize;

/// The most live price lookups the log keeps. The oldest go first.
const MAXIMUM_LOGGED_LOOKUPS: usize = 100;

/// How a live price lookup ended.
#[derive(Debug, Clone, Serialize)]
pub enum LiveQuoteOutcome {
    /// The app has no service for the booking site.
    NoService,
    /// The booking link is not one the service reads.
    UnsupportedLink,
    /// The request to the booking site failed or was refused, or requests were paused.
    Failed {
        /// What went wrong.
        error: String,
    },
    /// The site answered and has no trip at the planned departure with the planned rides.
    NoMatchingTrip,
    /// The site has the trip and no price for the class.
    NoPriceForClass,
    /// The site shows the trip and sells no ticket for it.
    NotSold,
    /// The site's price covers only part of the trip, so it is no price for the ticket.
    PartialPrice,
    /// The site gave a price in a currency the app does not convert.
    UnknownCurrency {
        /// The currency code.
        currency: String,
    },
    /// The site gave a price.
    Quoted {
        /// The price as shown in the app, in euro.
        price: Price,
    },
    /// The site has no trip with the planned trains, and sells a similar one.
    SimilarTrip(SimilarTrip),
}

/// One live price lookup.
#[derive(Debug, Clone, Serialize)]
pub struct LiveQuoteLogEntry {
    /// When the lookup was made, in RFC 3339 format.
    pub at: String,
    /// What was asked.
    pub request: LiveQuoteRequest,
    /// How it ended.
    pub outcome: LiveQuoteOutcome,
    /// Every trip with its prices that the site answered with, as it came back.
    pub site_answer: Option<serde_json::Value>,
    /// What the price model estimated for the ticket before it learned from the live price,
    /// so a report shows how far off the model is.
    pub model_estimate: Option<Price>,
}

/// Adds a lookup to the log, dropping the oldest when the log is full.
pub fn log_lookup(
    log: &mut Vec<LiveQuoteLogEntry>,
    request: &LiveQuoteRequest,
    outcome: LiveQuoteOutcome,
    site_answer: Option<serde_json::Value>,
    model_estimate: Option<Price>,
) {
    if log.len() >= MAXIMUM_LOGGED_LOOKUPS {
        log.remove(0);
    }
    log.push(LiveQuoteLogEntry {
        at: chrono::Local::now().to_rfc3339(),
        request: request.clone(),
        outcome,
        site_answer,
        model_estimate,
    });
}

#[cfg(test)]
mod tests {
    //! Shows how lookups enter the log and what a problem report contains about them.

    use btt_model::{
        EuroCents, LiveQuoteRequest, Price, PriceKind, PriceSource, TravelClass, UnixTimeMinutes,
    };

    use crate::live_quote_log;
    use crate::live_quote_log::{LiveQuoteLogEntry, LiveQuoteOutcome, log_lookup};

    /// Returns a request for a ticket on the SBB site, for a train that departs at `minute`.
    fn request(minute: u32) -> LiveQuoteRequest {
        LiveQuoteRequest {
            booking_link: "https://www.sbb.ch/en".into(),
            first_departure_time: UnixTimeMinutes(minute),
            ride_count: 1,
            train_labels: Vec::new(),
            travel_class: TravelClass::Second,
            site_search: None,
            run: None,
            refresh: false,
            accommodation: None,
        }
    }

    /// Returns a price in euro from the SBB site.
    fn price(euro: f64, kind: PriceKind) -> Price {
        Price {
            low: EuroCents::from_euro(euro),
            high: EuroCents::from_euro(euro),
            kind,
            source: PriceSource {
                name: "SBB booking site".into(),
                note: "The lowest price the site shows.".into(),
                as_of: None,
                page: None,
            },
            original: None,
        }
    }

    /// An entry keeps the live price next to the estimate and the answer of the site.
    ///
    /// The difference between the two prices shows how far off the price model was.
    #[test]
    fn a_priced_lookup_keeps_the_estimate_and_the_site_answer() {
        let mut log: Vec<LiveQuoteLogEntry> = Vec::new();
        let site_answer = serde_json::json!([{ "train": "IC 1", "price": 42.0 }]);
        log_lookup(
            &mut log,
            &request(5),
            LiveQuoteOutcome::Quoted {
                price: price(42.0, PriceKind::Live),
            },
            Some(site_answer.clone()),
            Some(price(35.0, PriceKind::Range)),
        );

        let [entry] = log.as_slice() else {
            panic!("The log has {} entries instead of one.", log.len());
        };
        assert_eq!(entry.request, request(5));
        assert_eq!(entry.site_answer, Some(site_answer));
        let LiveQuoteOutcome::Quoted { price: live } = &entry.outcome else {
            panic!("The outcome is {:?} instead of a price.", entry.outcome);
        };
        let estimate = entry.model_estimate.as_ref().unwrap();
        assert_eq!(live.low, EuroCents::from_euro(42.0));
        assert_eq!(estimate.low, EuroCents::from_euro(35.0));
        // The time is text in RFC 3339 format.
        assert!(chrono::DateTime::parse_from_rfc3339(&entry.at).is_ok());
    }

    /// A failed lookup serializes with the reason, as in the `tickets.json` file of a report.
    #[test]
    fn a_lookup_serializes_with_its_outcome() {
        let mut log = Vec::new();
        log_lookup(
            &mut log,
            &request(5),
            LiveQuoteOutcome::Failed {
                error: "refused".to_owned(),
            },
            None,
            None,
        );
        let json = serde_json::to_string(&log).unwrap();
        assert!(json.contains(r#""Failed":{"error":"refused"}"#));
        assert!(json.contains(r#""booking_link":"https://www.sbb.ch/en""#));
    }

    /// A full log drops its oldest lookup when a new one comes in.
    #[test]
    fn the_log_drops_the_oldest_lookup_when_full() {
        let mut log = Vec::new();
        for minute in 0..=u32::try_from(live_quote_log::MAXIMUM_LOGGED_LOOKUPS).unwrap() {
            log_lookup(
                &mut log,
                &request(minute),
                LiveQuoteOutcome::NoMatchingTrip,
                None,
                None,
            );
        }
        assert_eq!(log.len(), live_quote_log::MAXIMUM_LOGGED_LOOKUPS);
        assert_eq!(log[0].request.first_departure_time, UnixTimeMinutes(1));
    }
}
