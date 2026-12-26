# Quote a NetWeevil or Digitransit itinerary

Use this offline Python 3.10+ adapter to price a **planned** journey under a single-tap
zone policy. It emits one hypothetical [`validate` event](../../spec/events.md) per
transit boarding. You provide the complete zone coverage and a compatible fare policy.
The adapter uses the standard library and makes no network calls.

**Keep quotes separate from observed travel.** Never append these events to an account
journal or submit the resulting settlement instruction for collection. A quote issues
no ticket, validates no entitlement and authorizes no payment.

## Try both formats

Run from the repository root. The [NetWeevil](examples/netweevil.json) and
[Digitransit](examples/digitransit.json) responses are synthetic examples of the same
two boardings. Each command writes the full decision to stdout.

```sh
cargo build -p fare-solver-cli
examples=tools/transit/examples
policy=conformance/CF-SYS-HSL/ab-transfer/policy.json

python3 -m tools.transit netweevil --coverage "$examples/coverage-netweevil.json" \
  < "$examples/netweevil.json" |
  target/debug/fare solve "$policy" - --at 2026-06-10T09:00:00+03:00

python3 -m tools.transit digitransit --coverage "$examples/coverage-digitransit.json" \
  < "$examples/digitransit.json" |
  target/debug/fare solve "$policy" - --at 2026-06-10T09:00:00+03:00
```

Both return **320 EUR minor units** in `settlement_instruction.amount`. The two A+B
boardings are 60 minutes apart, inside the [test policy’s 90-minute transfer window](../../conformance/CF-SYS-HSL/DERIVATION.md#ab-transfer).
These are illustrative fares. Use the operator’s applicable policy and evaluation time
for your own quote.

## Supply authoritative zone coverage

1. Save one planner response. Select a single itinerary with `--itinerary N` (default 0).
   Run the same selection when listing and converting.
   ```sh
   python3 -m tools.transit netweevil --itinerary 0 --boardings < result.json
   ```
2. Use the returned rows as `legs` in the coverage file for
   [NetWeevil](examples/coverage-netweevil.json) or [Digitransit](examples/coverage-digitransit.json).
   For each row, add the policy’s `operator_ref` and the complete, nonempty, duplicate-free
   `zone_refs` from the authority for that route, trip, time and travelled segment.
   Match the IDs returned by that feed, including any Digitransit feed prefixes.
   Include required intermediate zones. Endpoint zone IDs, geometry, planner prices and
   stop names cannot establish fare coverage. If coverage is unknown, stop the quote.
3. Set an opaque test `account_ref` and a globally unique `quote_id`. Reuse the ID only
   for retries of that exact quote. Assign a new ID whenever the account, feed, schedule,
   coverage or policy changes. Use [FareEvent identifiers](../../spec/fare-event.schema.json)
   that fit the 128-character limit including prefixes. Keep personal and payment data out.
4. Pass `--coverage coverage.json` with the original planner response. Each row must match
   the route, trip, stops, mapped mode and both UTC times exactly. NetWeevil also requires
   the stored `feed_id` and the integer `run_index` from the transit leg. The scheduled
   departure (`occurred_at`) identifies the boarding. The arrival (`alighted_at`) distinguishes
   later visits to the same destination on a loop. If the same run visits a stop twice at
   the same time and the segment is ambiguous, decline the quote. Only the departure
   becomes a fare event.
   Duplicate JSON keys, mismatched coverage, unsupported legs and invalid timestamps fail
   with a diagnostic on stderr and no events on stdout.

For coverage files missing `alighted_at` or a NetWeevil `run_index`, rerun `--boardings`
on the saved response and confirm each segment’s complete zone list before quoting.
If the transit leg lacks a run index, obtain a fresh route result. Always use coverage
for the exact schedule revision. A feed can reuse both identifiers and times after a reroute.

The event source is `quote:<provider>:<quote_id>:<itinerary>`. Each event ID appends
`:<source_sequence>`, starting at 1. Route and stop IDs are prefixed with `route:` and
`stop:` so numeric GTFS IDs work. Match these references in your policy. Zones are sorted
by ASCII identifier. Walking legs create no event.

| NetWeevil | Digitransit | Event mode |
| --- | --- | --- |
| `bus` | `BUS` | `bus` |
| `tram` | `TRAM` | `tram` |
| `subway` | `SUBWAY` | `metro` |
| `rail` | `RAIL` | `rail` |
| `ferry` | `FERRY` | `ferry` |

## Planner contracts

### NetWeevil

The [CLI guide][net-guide] uses a [route request][net-request] with a loaded GTFS feed.
Set `FEED_ID` to the stored workspace ID. HSL’s [default catalogue ID in the workspace][net-id]
is `fi_hsl`. An [import with `--name hsl`][net-name] uses `hsl`. Adjust
[journey.json](examples/journey.json) to your feed and service date.

```sh
FEED_ID=fi_hsl
netweevil analyze transit-route --offline --feed "$FEED_ID" \
  --request tools/transit/examples/journey.json --out result.json
python3 -m tools.transit netweevil --feed-id "$FEED_ID" --boardings < result.json
```

NetWeevil can [download a catalogue selection on first use][net-offline].
`--offline` keeps routing local and requires the feed to be available locally.
The adapter rejects selectors such as `catalog:fi/hsl` and `catalog:fi` because
GTFS identifiers are local to one stored feed. For raw CLI output, pass the same
`--feed-id` when listing boardings and converting with `--coverage`. For the
`{service, result}` response from [`POST /v1/transit-route`][net-post], the
adapter reads [`service.feed_id`][net-service] from the [feed manifest][net-manifest]
and checks any supplied `--feed-id` against it. Keep that ID on every coverage row.

Here is the equivalent HTTP request to a local NetWeevil service. Use a scheduled,
single-feed request with walking connections, no realtime overlay and no timetable
edits. A [reroute][net-reroute] can change intermediate zones even when the trip,
stops and times still match. The adapter rejects [CLI `edits`][net-cli-edits] and
[HTTP `service.edits`][net-service]. Preserve feed attribution separately.

```sh
python3 -c 'import json, sys
json.dump({"feed_id": sys.argv[1], "request": json.load(sys.stdin)}, sys.stdout)' \
  "$FEED_ID" < tools/transit/examples/journey.json |
  curl -fsS -H 'Content-Type: application/json' --data-binary @- \
    http://127.0.0.1:8080/v1/transit-route > result.json
```

Index 0 selects the primary [route result][net-result]. Index 1 selects the first
[alternative][net-alt], and so on. Only `leg_type: transit` creates an event. Each
[leg][net-legs] supplies its own route ID. The top-level `route_id` identifies the
request. Add [`departure_s` and `arrival_s` to `time_context.time_origin_unix_s`][net-time]
to obtain the UTC instants, even for offsets beyond 24 hours.

Every [scheduled transit leg][net-ride] carries a [`run_index`][net-run], an unsigned
32-bit JSON integer. Zero is valid. Each service date and frequency departure has its own
run within that imported timetable. On a loop, two vehicles sharing a GTFS trip ID can
serve the same endpoints at the same times via different stops. Use the run index in the
zone lookup and coverage row. It stays local to the quote and does not enter the fare event.

### HSL Digitransit / OpenTripPlanner 2

Use [HSL’s routing endpoint][hsl-endpoint] and the [example GraphQL query](examples/hsl.graphql).
Edit the locations and departure to match the available schedule. The hosting client
must supply its own [subscription header][hsl-key] when using the public endpoint.

```sh
curl -fsS https://api.digitransit.fi/routing/v2/hsl/gtfs/v1 \
  -H 'Content-Type: application/graphql' \
  -H "digitransit-subscription-key: $DIGITRANSIT_KEY" \
  --data-binary @tools/transit/examples/hsl.graphql > result.json
python3 -m tools.transit digitransit --boardings < result.json
```

Index N selects [`data.planConnection.edges[N].node.legs`][hsl-plan].
Use the [scheduled start and end][otp-legs] with explicit offsets and whole seconds.
The adapter accepts [JavaScript ISO times][hsl-ui] such as `2026-06-10T05:00:00.000Z`.
One to nine zero fractional digits are allowed. Nonzero fractions fail validation.
The query requests scheduled routing. The quote ignores live delay estimates.
GraphQL and routing errors, missing stop or trip data, interlined legs where the
rider can stay aboard, and walking-only itineraries fail explicitly.

For each transit leg, the query requests [`pickupType` and `dropoffType`][otp-legs].
The adapter accepts [`SCHEDULED`][otp-pickup] and rejects `NONE`, `CALL_AGENCY` and
`COORDINATE_WITH_DRIVER`. A null or omitted field supplies no restriction information.
In that case, confirm regular boarding and alighting with the operator before quoting.

Quotes require [trip status][otp-status] and the [boarding and alighting calls][otp-calls]
in `stopCalls`. Canceled trips, added trips, modified stop patterns and canceled
endpoints fail explicitly. A call with `realTime: null` has no live information.
If a saved query selected only `realTimeTripState.canceled`, `--boardings` can still
list the segments. For a quote, rerun [the full query](examples/hsl.graphql) and
confirm coverage against that response.

## Python and edge requests

With the [Python bindings](../../bindings/python) installed, pass the same events to
the Rust solver. `boardings(provider, response, itinerary=0)` returns the rows for your
zone lookup. For raw NetWeevil results, supply `feed_id=` to both `boardings` and
`quote_events`. Use `decode_json` on the original bytes so duplicate keys are detected
before conversion. Invalid inputs raise `ValueError`.

```python
import json
from pathlib import Path

import fare_solver as fs
from tools.transit import decode_json, quote_events

examples = Path("tools/transit/examples")
response = decode_json((examples / "netweevil.json").read_bytes())
coverage = decode_json((examples / "coverage-netweevil.json").read_bytes())
rows = quote_events("netweevil", response, coverage)
policy = fs.Policy.from_json_path("conformance/CF-SYS-HSL/ab-transfer/policy.json")
events = [fs.Event.from_dict(row) for row in rows]
at = "2026-06-10T09:00:00+03:00"
decision = fs.solve(policy, events, at=at)
print(decision.total.to_dict())

request = json.dumps({
    "request_id": "demo-quote-1",
    "compiled_ir_digest": policy.ir_digest,
    "evaluation_time": at,
    "events": rows,
}).encode("utf-8")
assert json.loads(fs.solve_request(policy, request)) == decision.to_dict()
```

The same four-field body works with [`POST /v1/solve`](../../spec/edge.md) on an edge
worker loaded with that exact policy. Supply a separate opaque request ID per quote
and preserve the request bytes for retries. Run the worker with `--port 8081` when
NetWeevil already occupies port 8080. Keep hypothetical journeys isolated from
validator queues and real account histories.

Run `python3 -m unittest discover -s tools/transit -v`. The integration tests run when
`jsonschema`, `fare_solver` and a built CLI (`target/debug/fare` or `FARE_BIN`) are available.

## Reproduce the provider checks

- **NetWeevil** — Use the [two-line GTFS fixture][net-fixture] in the pinned
  [08:40 arrive-by test][net-arrive]. Serialize its `TransitRouteResult` with
  `serde_json` and pipe it to `python3 -m tools.transit netweevil --feed-id fixture --boardings`.
  The two metro rides on 2026-05-11 run 06:05–06:10 and 06:15–06:25 UTC. With explicit
  A+B coverage on both, the illustrated transfer policy charges 320 EUR minor units.
  Setting `transfer_slack_s` to 400 produces an unreachable result and no events.
- **Digitransit** — Use `graphql-core==3.2.6` to build the [pinned OTP schema][otp-legs]
  and validate [the query](examples/hsl.graphql). Run `execute_sync` with `root_value`
  set to the `data` object in the [example response](examples/digitransit.json).
  Expect the same `data` object and no errors. This checks the schema offline.

[net-guide]: https://github.com/elqniemi/netweevil/blob/94951ef690d829dc70f3282b03565e71203b7a9f/docs/guides/transit.md#L280-L344
[net-id]: https://github.com/elqniemi/netweevil/blob/94951ef690d829dc70f3282b03565e71203b7a9f/docs/guides/transit-catalogue.md#L159-L180
[net-name]: https://github.com/elqniemi/netweevil/blob/94951ef690d829dc70f3282b03565e71203b7a9f/docs/guides/transit-catalogue.md#L39-L47
[net-offline]: https://github.com/elqniemi/netweevil/blob/94951ef690d829dc70f3282b03565e71203b7a9f/docs/guides/transit-catalogue.md#L90-L107
[net-manifest]: https://github.com/elqniemi/netweevil/blob/94951ef690d829dc70f3282b03565e71203b7a9f/crates/api/src/transit.rs#L278-L285
[net-request]: https://github.com/elqniemi/netweevil/blob/94951ef690d829dc70f3282b03565e71203b7a9f/examples/requests/transit_openov_groningen.json
[net-post]: https://github.com/elqniemi/netweevil/blob/94951ef690d829dc70f3282b03565e71203b7a9f/docs/api/openapi.yaml#L2826-L2895
[net-service]: https://github.com/elqniemi/netweevil/blob/94951ef690d829dc70f3282b03565e71203b7a9f/docs/api/openapi.yaml#L13763-L13801
[net-cli-edits]: https://github.com/elqniemi/netweevil/blob/94951ef690d829dc70f3282b03565e71203b7a9f/crates/cli/src/analyze.rs#L1585-L1617
[net-reroute]: https://github.com/elqniemi/netweevil/blob/94951ef690d829dc70f3282b03565e71203b7a9f/docs/api/openapi.yaml#L13343-L13365
[net-fixture]: https://github.com/elqniemi/netweevil/blob/94951ef690d829dc70f3282b03565e71203b7a9f/crates/transit/src/tests/fixtures.rs#L146-L165
[net-arrive]: https://github.com/elqniemi/netweevil/blob/94951ef690d829dc70f3282b03565e71203b7a9f/crates/transit/src/tests/arrive_by.rs#L61-L87
[net-result]: https://github.com/elqniemi/netweevil/blob/94951ef690d829dc70f3282b03565e71203b7a9f/docs/api/openapi.yaml#L13938-L13992
[net-alt]: https://github.com/elqniemi/netweevil/blob/94951ef690d829dc70f3282b03565e71203b7a9f/crates/transit/src/router.rs#L1164-L1220
[net-legs]: https://github.com/elqniemi/netweevil/blob/94951ef690d829dc70f3282b03565e71203b7a9f/crates/transit/src/model.rs#L1017-L1067
[net-ride]: https://github.com/elqniemi/netweevil/blob/94951ef690d829dc70f3282b03565e71203b7a9f/crates/transit/src/legs.rs#L111-L124
[net-run]: https://github.com/elqniemi/netweevil/blob/94951ef690d829dc70f3282b03565e71203b7a9f/docs/guides/transit.md#L487-L490
[net-time]: https://github.com/elqniemi/netweevil/blob/94951ef690d829dc70f3282b03565e71203b7a9f/docs/guides/transit.md#L900-L925
[hsl-endpoint]: https://github.com/HSLdevcom/digitransit-site/blob/3257170474bc631289780b76ab212e1eeb1fa58e/src/pages/en/developers/apis/1-routing-api/index.md#L21-L40
[hsl-key]: https://github.com/HSLdevcom/digitransit-site/blob/3257170474bc631289780b76ab212e1eeb1fa58e/src/pages/en/developers/api-registration/index.md#L25
[hsl-ui]: https://github.com/HSLdevcom/digitransit-ui/blob/a5a1f2f41637a4e57807c254524975c55f3a8cf1/test/unit/client/component/itinerary/TransitLeg.test.jsx#L38-L55
[hsl-plan]: https://github.com/HSLdevcom/digitransit-site/blob/3257170474bc631289780b76ab212e1eeb1fa58e/src/pages/en/developers/apis/1-routing-api/itinerary-planning/index.md#L48-L83
[otp-legs]: https://github.com/HSLdevcom/OpenTripPlanner/blob/9f7275baf6b6c60699847c0c79673f920181f5fb/application/src/main/resources/org/opentripplanner/apis/gtfs/schema.graphqls#L902-L1101
[otp-status]: https://github.com/HSLdevcom/OpenTripPlanner/blob/9f7275baf6b6c60699847c0c79673f920181f5fb/application/src/main/resources/org/opentripplanner/apis/gtfs/schema.graphqls#L2299-L2313
[otp-calls]: https://github.com/HSLdevcom/OpenTripPlanner/blob/9f7275baf6b6c60699847c0c79673f920181f5fb/application/src/main/resources/org/opentripplanner/apis/gtfs/schema.graphqls#L405-L413
[otp-pickup]: https://github.com/HSLdevcom/OpenTripPlanner/blob/9f7275baf6b6c60699847c0c79673f920181f5fb/application/src/main/resources/org/opentripplanner/apis/gtfs/schema.graphqls#L3944-L3953
