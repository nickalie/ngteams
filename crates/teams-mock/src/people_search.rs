//! Substrate's results search (`POST searchservice/api/v2/query`, `docs/protocol/search.md`), people only: the lab
//! accounts a, b and c, made up, whose name or address holds the query (any case), in the shape `teams-proto` reads
//! (`EntitySets`, each of `ResultSets` of `Results` whose `Source` is the person). A request for another kind gets an
//! empty set; a body that is not JSON a 400 with no body.

use serde_json::{Value, json};
use wiremock::{Request, ResponseTemplate};

use crate::chatsvc::{json, status};

/// The people the search finds: (MRI, name, address).
const PEOPLE: [(&str, &str, &str); 3] = [
    (crate::LAB_A, "Lab A", "lab-a@lab.example.com"),
    (crate::LAB_B, "Lab B", "lab-b@lab.example.com"),
    (crate::LAB_C, "Lab C", "lab-c@lab.example.com"),
];

/// The answer to `request` when it is the results search; `None` for any other request.
pub(crate) fn serve(request: &Request) -> Option<ResponseTemplate> {
    if request.method.as_str() != "POST" || request.url.path() != "/searchservice/api/v2/query" {
        return None;
    }
    let Ok(body) = serde_json::from_slice::<Value>(&request.body) else {
        return Some(status(400));
    };
    let sets: Vec<Value> = body
        .get("EntityRequests")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(entity_set)
        .collect();
    Some(json(200, &json!({ "EntitySets": sets })))
}

fn entity_set(asked: &Value) -> Value {
    let kind = asked.get("entityType").and_then(Value::as_str).unwrap_or_default();
    let query = asked
        .pointer("/query/queryString")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    let results: Vec<Value> = PEOPLE
        .into_iter()
        .filter(|_| kind == "People")
        .filter(|(_, name, address)| name.to_lowercase().contains(&query) || address.to_lowercase().contains(&query))
        .map(|(mri, name, address)| {
            json!({
                "Id": mri,
                "Type": "People",
                "Source": {
                    "MRI": mri,
                    "DisplayName": name,
                    "UserPrincipalName": address,
                    "EmailAddresses": [address],
                    "PeopleType": "Person",
                    "PeopleSubtype": "OrganizationUser",
                },
            })
        })
        .collect();
    json!({
        "EntityType": kind,
        "ResultSets": [{ "Total": results.len(), "MoreResultsAvailable": false, "Results": results }],
    })
}

#[cfg(test)]
mod tests {
    use teams_proto::{SearchKind, SubstrateSearch};

    use super::*;

    fn found(query: &str, kinds: &[SearchKind]) -> teams_proto::Found {
        let search = SubstrateSearch::query(query, kinds, 25, 0);
        let answer = entity_sets(search.body());
        search.read_answer(&serde_json::to_vec(&answer).unwrap()).unwrap()
    }

    fn entity_sets(body: &Value) -> Value {
        let sets: Vec<Value> = body["EntityRequests"]
            .as_array()
            .unwrap()
            .iter()
            .map(entity_set)
            .collect();
        json!({ "EntitySets": sets })
    }

    #[test]
    fn a_people_query_finds_the_lab_accounts_by_address_or_name_as_teams_proto_reads_them() {
        let people = found("LAB-B@lab.example.com", &[SearchKind::People]).people;
        assert_eq!(people.len(), 1);
        assert_eq!(people[0].mri.as_deref(), Some(crate::LAB_B));
        assert_eq!(people[0].name, "Lab B");
        assert_eq!(people[0].email.as_deref(), Some("lab-b@lab.example.com"));
        assert_eq!(found("lab ", &[SearchKind::People]).people.len(), 3);
        assert!(
            found("nobody@lab.example.test", &[SearchKind::People])
                .people
                .is_empty()
        );
    }

    #[test]
    fn another_kind_finds_nobody() {
        let found = found("Lab", &[SearchKind::Messages, SearchKind::Files]);
        assert!(found.people.is_empty() && found.messages.is_empty() && found.files.is_empty());
    }
}
