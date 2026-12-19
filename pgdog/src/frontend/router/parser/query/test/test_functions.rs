use bytes::Bytes;

use super::setup::*;
use crate::frontend::router::parser::Shard;

#[test]
fn test_configured_write_functions() {
    let mut config = (*crate::config::config()).clone();
    config.config.general.write_function_list =
        vec!["pg_notify".into(), "app.publish".into(), "MixedCase".into()];

    for (query, writes) in [
        ("SELECT pg_notify('events', 'changed')", true),
        ("SELECT pg_catalog.pg_notify('events', 'changed')", true),
        ("SELECT PG_NOTIFY('events', 'changed')", true),
        ("SELECT app.publish()", true),
        ("SELECT other.publish()", false),
        ("SELECT publish()", false),
        ("SELECT \"MixedCase\"()", true),
        ("SELECT mixedcase()", false),
        ("SELECT length('read only')", false),
        ("SELECT nextval('sequence')", true),
        ("SELECT setval('sequence', 1)", true),
        ("SELECT (SELECT pg_notify('events', 'changed'))", true),
        ("SELECT 1 WHERE app.publish() IS NOT NULL", true),
        (
            "WITH event AS (SELECT app.publish()) SELECT * FROM event",
            true,
        ),
    ] {
        let mut test = QueryParserTest::new_with_config(&config);
        let command = test.execute(vec![Query::new(query).into()]);
        assert_eq!(command.route().is_write(), writes, "{query}");
    }
}

#[test]
fn test_configured_write_function_prepared() {
    let mut config = (*crate::config::config()).clone();
    config.config.general.write_function_list = vec!["pg_notify".into()];
    let mut test = QueryParserTest::new_with_config(&config);
    let command = test.execute(vec![
        Parse::named("notify", "SELECT pg_notify($1, $2)").into(),
        Bind::new_params(
            "notify",
            &[
                crate::net::bind::Parameter {
                    len: 6,
                    data: Bytes::from_static(b"events"),
                },
                crate::net::bind::Parameter {
                    len: 7,
                    data: Bytes::from_static(b"changed"),
                },
            ],
        )
        .into(),
    ]);
    assert!(command.route().is_write());
}

#[test]
fn test_empty_write_function_list_preserves_routing() {
    let mut config = (*crate::config::config()).clone();
    config.config.general.write_function_list.clear();
    let mut test = QueryParserTest::new_with_config(&config);
    let command = test.execute(vec![Query::new("SELECT app.publish()").into()]);
    assert!(!command.route().is_write());
}

#[test]
fn test_write_function_advisory_lock() {
    let mut test = QueryParserTest::new();

    let command = test.execute(vec![Query::new("SELECT pg_advisory_lock(123)").into()]);

    assert!(command.route().is_write());
}

/// Test every variant of pg_advisory "class" functions to ensure that they
/// all correctly deterministically hash to a Shard # based on the
/// lock ID specified.
#[test]
fn test_advisory_lock_routes_by_lock_id() {
    use crate::frontend::router::parser::route::{OverrideReason, ShardSource};

    let lock_on_shard_0 = 606;
    let lock_on_shard_1 = 505;

    let functions = [
        "pg_advisory_lock",
        "pg_advisory_lock_shared",
        "pg_try_advisory_lock",
        "pg_try_advisory_lock_shared",
        "pg_advisory_xact_lock",
        "pg_advisory_xact_lock_shared",
        "pg_try_advisory_xact_lock",
        "pg_try_advisory_xact_lock_shared",
        "pg_advisory_unlock",
    ];

    for function in functions {
        for (lock, shard) in [(lock_on_shard_0, 0), (lock_on_shard_1, 1)] {
            let mut test = QueryParserTest::new();
            let command = test.execute(vec![
                Query::new(format!("SELECT {function}({lock})")).into(),
            ]);
            let route = command.route();

            assert_eq!(route.shard(), &Shard::Direct(shard));
            assert_eq!(
                route.shard_with_priority().source(),
                &ShardSource::Override(OverrideReason::AdvisoryLock)
            );
        }
    }
}

#[test]
fn test_write_functions_prepared() {
    let mut test = QueryParserTest::new();
    let command = test.execute(vec![
        Parse::named("test", "SELECT pg_advisory_lock($1) IS NOT NULL").into(),
        Bind::new_params(
            "test",
            &[crate::net::bind::Parameter {
                len: 4,
                data: Bytes::from(b"1234".to_vec()),
            }],
        )
        .into(),
    ]);
    assert!(command.route().is_write());
    assert_eq!(command.route().shard(), &Shard::Direct(0));
}

#[test]
fn test_write_function_nextval() {
    let mut test = QueryParserTest::new();

    let command = test.execute(vec![Query::new("SELECT nextval('234')").into()]);

    assert!(command.route().is_write());
}

#[test]
fn test_cross_shard_install_sharded_sequence() {
    let mut test = QueryParserTest::new();

    let command = test.execute(vec![
        Query::new("SELECT pgdog.install_sharded_sequence('foo', 'id')").into(),
    ]);

    assert!(command.route().is_cross_shard());
}

#[test]
fn test_install_sharded_sequence_without_schema_not_cross_shard() {
    // Without the `pgdog.` schema qualifier we should not flag the call
    // as a cross-shard function — it could be any user-defined function.
    let mut test = QueryParserTest::new();

    let command = test.execute(vec![
        Query::new("SELECT install_sharded_sequence('foo', 'id')").into(),
    ]);

    assert!(!command.route().is_cross_shard());
}
