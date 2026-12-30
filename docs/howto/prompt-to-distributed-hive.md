# Feed and Evaluate a Hive Locally

The Rust feed handler cycles through built-in content for `turns` events.
Feed and evaluation each use a separate `LocalEventBus`, so a feed call
does not populate a later evaluation. The binary has no `hive` subcommand.

## Before you start

You need:

- A Rust project that depends on `amplihack-cli`

## Call the handlers

Call `run_hive_feed` and `run_hive_eval` without external infrastructure:

```rust
use amplihack_cli::commands::hive_haymaker::{
    HiveFeedArgs, HiveEvalArgs, run_hive_feed, run_hive_eval, format_eval_text,
};

let feed_args = HiveFeedArgs {
    deployment_id: "my-hive".into(),
    turns: 25,
    topic: None,
    sb_conn_str: String::new(),
};
run_hive_feed(&feed_args)?;

let eval_args = HiveEvalArgs {
    deployment_id: "my-hive".into(),
    repeats: 3,
    wait_for_ready: 0,
    timeout: 600,
    topic: None,
    sb_conn_str: String::new(),
    output: Default::default(),
};
let result = run_hive_eval(&eval_args)?;
println!("{}", format_eval_text(&result));
```

The handler logs `info!` and `warn!` events and returns a typed
`HiveEvalResult`. With an empty `sb_conn_str` it operates entirely
in-process against `LocalEventBus`.

## Verify the run

The `HiveEvalResult` returned by `run_hive_eval` contains the per-round
question/answer breakdown and an aggregate confidence score. There is no
shipped `hive status` command; inspect the returned struct or, in tests,
use the `LocalEventBus` accessor directly.

## See also

- [Hive Orchestration](../concepts/hive-orchestration.md)
- [Hive Mind: Distributed Topology](../concepts/hive-mind-distributed.md)
- [Deploy a Hive Swarm](./deploy-hive-swarm.md) (Azure deployment walkthrough)
- [Hive API reference](../reference/hive-api.md)
