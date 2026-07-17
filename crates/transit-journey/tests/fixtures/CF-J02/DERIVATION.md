# CF-J02 journey-reconstruction hand derivations

Expected legs in `journey-reconstruction.json` are derived directly from J-02 and the canonical
ordering contract in `spec/events.md`. They were not produced by the journey implementation.

All cases use the complete reachable-event priority table `tap_in = 10`, `tap_out = 20`, and
`validate = 30`. Before reconstruction, accepted events are ordered by occurrence instant,
priority, source ID, unsigned source sequence, and event ID. The explicit evaluation instant is
the only time input.

## `pairing`

1. `evt_pair_in` at `08:00Z` sorts before `evt_pair_out` at `08:20Z`.
2. Tap-in opens at `stop_a`; tap-out closes at `stop_b` after exactly 1,200 seconds, below the
   3,600-second timeout.
3. The only leg therefore spans `[08:00Z, 08:20Z]`, cites both events, and has closure `paired`.

## `single-tap`

1. The sole event is `evt_single_validate` at `10:00Z`, so ordering is unchanged.
2. In `single_tap` mode each validation is a complete boarding leg at its occurrence instant.
3. The only leg starts and ends at `10:00Z`, cites the validation as its start event, has no end
   event or destination, and has closure `single_tap`.

## `timeout-closure`

1. The sole tap-in is `evt_timeout_in` at `12:00Z` and the timeout is exactly 1,800 seconds.
2. Its deadline is therefore `12:30Z`. The explicit evaluation instant `13:00Z` is on or after
   that deadline, so closure occurs at the deadline, not at evaluation time.
3. The only leg spans `[12:00Z, 12:30Z]`, cites no synthesized end event or destination, and has
   closure `timeout`.

## `out-of-order-replay`

1. Arrival order is tap-out at `14:15Z`, then tap-in at `14:00Z`.
2. Canonical replay sorts `evt_replay_in` before `evt_replay_out` by occurrence instant. Arrival
   order therefore cannot affect state-machine order.
3. The only leg spans `[14:00Z, 14:15Z]` from `stop_g` to `stop_h`, cites both events, and has
   closure `paired`; it is byte-for-byte equal to replay of the canonical arrival permutation.
