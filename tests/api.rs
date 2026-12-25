use std::{
    collections::HashMap,
    path::Path,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use alloy::{
    node_bindings::Anvil,
    primitives::{Address, U256},
    providers::{Provider, RootProvider},
};
use axum::{Json, Router, extract::State, routing::post};
use reqwest::{Client, StatusCode, header::CONTENT_TYPE};
use rust_chain::{address::AddressFormat, cache::RedisCache, counter::Counter, routes};
use serde_json::{Value, json};
use tokio::{net::TcpListener, sync::Notify};

#[derive(Clone, Copy)]
enum MockReply {
    Success {
        number: U256,
        block: u64,
        contract: Address,
    },
    Queries {
        account: Address,
        token: Address,
        balance: U256,
        height: u64,
    },
    EmptyContractResult,
    HttpError,
    RpcError,
    Stall,
}

const TRANSACTION_HASH: &str = "0x0000000000000000000000000000000000000000000000000000000000000007";

fn transaction_details(account: Address, token: Address) -> Value {
    json!({
        "hash": TRANSACTION_HASH,
        "from": format!("{account:#x}"),
        "to": format!("{token:#x}"),
        "blockNumber": "0x7b",
        "value": "0x100",
        "chainSpecificField": "preserved"
    })
}

fn block_details(height: u64) -> Value {
    json!({
        "number": format!("0x{height:x}"),
        "hash": "0x0000000000000000000000000000000000000000000000000000000000000008",
        "timestamp": "0x1234",
        "transactions": [TRANSACTION_HASH],
        "stateRoot": "0x"
    })
}

async fn serve(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap()
    });
    url
}

async fn start_api(counter: Counter) -> String {
    serve(routes::router(counter)).await
}

async fn start_mock_api(reply: MockReply) -> String {
    start_api(mock_counter(reply, Address::with_last_byte(1)).await).await
}

async fn mock_counter(reply: MockReply, address: Address) -> Counter {
    Counter::new(mock_provider(reply).await, address)
}

async fn mock_provider(reply: MockReply) -> RootProvider {
    let rpc_url = serve(Router::new().route("/", post(mock_rpc)).with_state(reply)).await;
    RootProvider::new_http(rpc_url.parse().unwrap())
}

async fn mock_rpc(
    State(reply): State<MockReply>,
    Json(request): Json<Value>,
) -> Result<Json<Value>, StatusCode> {
    let mut response = json!({ "jsonrpc": "2.0", "id": request["id"] });
    match reply {
        MockReply::Success {
            number,
            block,
            contract,
        } => {
            response["result"] = match request["method"].as_str() {
                Some("eth_call") => {
                    assert_eq!(request["params"][0]["to"], json!(format!("{contract:#x}")));
                    let transaction = &request["params"][0];
                    let input = transaction.get("input").or_else(|| transaction.get("data"));
                    assert_eq!(input, Some(&json!("0x8381f58a")));
                    assert_eq!(request["params"][1], json!("latest"));
                    json!(format!("0x{number:064x}"))
                }
                Some("eth_blockNumber") => json!(format!("0x{block:x}")),
                method => panic!("unexpected RPC method {method:?}"),
            };
        }
        MockReply::RpcError => {
            response["error"] = json!({ "code": -32000, "message": "mock node failure" });
        }
        MockReply::Queries {
            account,
            token,
            balance,
            height,
        } => {
            response["result"] = match request["method"].as_str() {
                Some("eth_getBalance") => {
                    assert_eq!(
                        request["params"],
                        json!([format!("{account:#x}"), "latest"])
                    );
                    json!(format!("0x{balance:x}"))
                }
                Some("eth_call") => {
                    let transaction = &request["params"][0];
                    assert_eq!(transaction["to"], json!(format!("{token:#x}")));
                    let input = transaction.get("input").or_else(|| transaction.get("data"));
                    assert_eq!(
                        input,
                        Some(&json!(format!(
                            "0x70a08231000000000000000000000000{account:x}"
                        )))
                    );
                    assert_eq!(request["params"][1], "latest");
                    json!(format!("0x{balance:064x}"))
                }
                Some("eth_getTransactionByHash") => {
                    if request["params"] == json!([TRANSACTION_HASH]) {
                        transaction_details(account, token)
                    } else {
                        Value::Null
                    }
                }
                Some("eth_getBlockByNumber") => {
                    assert_eq!(request["params"][1], false);
                    if request["params"][0] == "latest"
                        || request["params"][0] == format!("0x{height:x}")
                    {
                        block_details(height)
                    } else {
                        Value::Null
                    }
                }
                method => panic!("unexpected RPC method {method:?}"),
            };
        }
        MockReply::HttpError => return Err(StatusCode::SERVICE_UNAVAILABLE),
        MockReply::EmptyContractResult => {
            assert_eq!(request["method"], "eth_call");
            response["result"] = json!("0x");
        }
        MockReply::Stall => std::future::pending::<()>().await,
    }
    Ok(Json(response))
}

fn http_client() -> Client {
    Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap()
}

async fn scrape_metrics(url: &str) -> String {
    let response = http_client()
        .get(format!("{url}/metrics"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert!(
        response.headers()[CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/plain; version=0.0.4")
    );
    response.text().await.unwrap()
}

#[tokio::test]
async fn liveness_is_local_and_readiness_checks_the_default_rpc_with_failover() {
    let failing = mock_counter(MockReply::RpcError, Address::ZERO).await;
    let client = http_client();
    let url = start_api(failing.clone()).await;
    assert_response(
        &client,
        &url,
        "/health",
        StatusCode::OK,
        json!({"status":"ok"}),
    )
    .await;
    assert!(
        !scrape_metrics(&url)
            .await
            .contains("rust_chain_rpc_attempts_total")
    );
    for path in ["/health", "/ready"] {
        let probe = client.head(format!("{url}{path}")).send().await.unwrap();
        assert_eq!(probe.headers()["cache-control"], "no-store", "{path}");
    }
    assert_response(
        &client,
        &url,
        "/ready",
        StatusCode::SERVICE_UNAVAILABLE,
        json!({"status":"unavailable"}),
    )
    .await;

    let success = mock_provider(MockReply::Success {
        number: U256::ZERO,
        block: 0,
        contract: Address::ZERO,
    })
    .await;
    let counters = HashMap::from([
        ("eth".into(), failing.clone().with_fallbacks(vec![success])),
        ("other".into(), failing),
    ]);
    let url = serve(routes::multi_router("eth", counters).unwrap()).await;
    assert_response(
        &client,
        &url,
        "/ready",
        StatusCode::OK,
        json!({"status":"ready"}),
    )
    .await;
    let metrics = scrape_metrics(&url).await;
    assert!(
        metrics.contains(
            r#"rust_chain_rpc_attempts_total{chain="eth",endpoint="1",outcome="error"} 1"#
        ),
        "{metrics}"
    );
    assert!(
        metrics.contains(
            r#"rust_chain_rpc_attempts_total{chain="eth",endpoint="2",outcome="success"} 1"#
        ),
        "{metrics}"
    );
    assert!(!metrics.contains("other"));
    assert!(!metrics.contains("rust_chain_http_requests_total"));
}

#[tokio::test]
async fn metrics_use_route_templates_and_isolate_routers() {
    let url = start_mock_api(MockReply::RpcError).await;
    let client = http_client();
    for account in [Address::ZERO, Address::with_last_byte(1)] {
        let response = client
            .get(format!("{url}/balance/{account:#x}"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    }
    let metrics = scrape_metrics(&url).await;
    assert!(
        metrics.contains(
            r#"rust_chain_http_requests_total{route="/balance/{address}",status="502"} 2"#
        ),
        "{metrics}"
    );
    assert!(metrics.contains(
        r#"rust_chain_http_request_duration_seconds_count{route="/balance/{address}"} 2"#
    ));
    assert!(metrics.contains("rust_chain_http_requests_in_flight 0"));
    assert!(!metrics.contains("0x000000"));
    assert!(!metrics.contains("127.0.0.1"));
    let other = start_mock_api(MockReply::RpcError).await;
    assert!(
        !scrape_metrics(&other)
            .await
            .contains("rust_chain_http_requests_total")
    );
}

#[tokio::test]
async fn rate_limit_is_shared_across_routes_and_ignores_forwarded_headers() {
    let counter = mock_counter(MockReply::RpcError, Address::ZERO).await;
    let app = routes::multi_router_with_limit("eth", HashMap::from([("eth".into(), counter)]), 1)
        .unwrap();
    let url = serve(app).await;
    let client = http_client();
    let response = client
        .get(format!("{url}/balance/invalid"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let response = client
        .get(format!("{url}/chains/eth/block"))
        .header("x-forwarded-for", "192.0.2.123")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.headers()["retry-after"], "1");
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"code":"rate_limited","message":"Too many requests"})
    );
    assert_response(
        &client,
        &url,
        "/health",
        StatusCode::OK,
        json!({"status":"ok"}),
    )
    .await;
    let metrics = scrape_metrics(&url).await;
    assert!(
        metrics.contains(
            r#"rust_chain_http_requests_total{route="/chains/{chain}/block",status="429"} 1"#
        ),
        "{metrics}"
    );
}

#[tokio::test]
async fn limits_in_flight_queries_per_chain_across_default_and_named_routes() {
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let handler = {
        let started = started.clone();
        let release = release.clone();
        move |Json(request): Json<Value>| {
            let started = started.clone();
            let release = release.clone();
            async move {
                started.notify_one();
                release.notified().await;
                Json(json!({"id":request["id"],"jsonrpc":"2.0","result":"0x7b"}))
            }
        }
    };
    let rpc = serve(Router::new().route("/", post(handler))).await;
    let eth = Counter::new(RootProvider::new_http(rpc.parse().unwrap()), Address::ZERO);
    assert!(eth.clone().with_rpc_limit(0).is_err());
    let bsc = mock_counter(
        MockReply::Success {
            number: U256::ZERO,
            block: 456,
            contract: Address::ZERO,
        },
        Address::ZERO,
    )
    .await;
    let counters = HashMap::from([
        ("eth".into(), eth.with_rpc_limit(1).unwrap()),
        ("bsc".into(), bsc.with_rpc_limit(1).unwrap()),
    ]);
    let url = serve(routes::multi_router("eth", counters).unwrap()).await;
    let client = http_client();
    let first = tokio::spawn(client.get(format!("{url}/block")).send());
    tokio::time::timeout(Duration::from_secs(3), started.notified())
        .await
        .unwrap();
    assert!(
        scrape_metrics(&url)
            .await
            .contains("rust_chain_http_requests_in_flight 1")
    );
    assert_response(
        &client,
        &url,
        "/ready",
        StatusCode::SERVICE_UNAVAILABLE,
        json!({"status":"unavailable"}),
    )
    .await;
    assert_response(
        &client,
        &url,
        "/chains/eth/number",
        StatusCode::SERVICE_UNAVAILABLE,
        json!({"code":"rpc_busy","message":"Chain RPC concurrency limit reached"}),
    )
    .await;
    assert_response(
        &client,
        &url,
        "/chains/bsc/block",
        StatusCode::OK,
        json!("456"),
    )
    .await;
    release.notify_one();
    assert_eq!(first.await.unwrap().unwrap().status(), StatusCode::OK);
    release.notify_one();
    assert_response(
        &client,
        &url,
        "/chains/eth/block",
        StatusCode::OK,
        json!("123"),
    )
    .await;
}

#[tokio::test]
async fn bypasses_unresponsive_redis_without_losing_rpc_failover() {
    let stalled = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let redis_url = format!("redis://{}/", stalled.local_addr().unwrap());
    assert!(RedisCache::new(&redis_url, 0).is_err());
    assert!(RedisCache::new(&redis_url, 3601).is_err());
    assert!(RedisCache::new("invalid", 3).is_err());
    let cache = RedisCache::new(&redis_url, 3).unwrap();
    let counter = mock_counter(MockReply::HttpError, Address::ZERO)
        .await
        .with_fallbacks(vec![
            mock_provider(MockReply::Success {
                number: U256::ZERO,
                block: 123,
                contract: Address::ZERO,
            })
            .await,
        ])
        .with_cache(cache, "unavailable");
    let url = start_api(counter).await;
    tokio::time::timeout(
        Duration::from_secs(2),
        assert_response(&http_client(), &url, "/block", StatusCode::OK, json!("123")),
    )
    .await
    .unwrap();
    let metrics = scrape_metrics(&url).await;
    assert!(
        metrics.contains(r#"rust_chain_cache_events_total{chain="default",event="read_error"} 1"#)
    );
    assert!(metrics.contains(
        r#"rust_chain_rpc_attempts_total{chain="default",endpoint="2",outcome="success"} 1"#
    ));
}

#[tokio::test]
#[ignore = "requires TEST_REDIS_URL pointing to a test Redis instance"]
async fn redis_caches_successful_reads_by_chain_and_address_until_expiry() {
    let redis_url = std::env::var("TEST_REDIS_URL").expect("set TEST_REDIS_URL");
    let cache = RedisCache::new(&redis_url, 1).unwrap();
    let namespace = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let calls = Arc::new(AtomicUsize::new(0));
    let requests = calls.clone();
    let rpc = serve(Router::new().route(
        "/",
        post(move |Json(request): Json<Value>| {
            let count = requests.fetch_add(1, Ordering::Relaxed) + 1;
            async move {
                let result = match request["method"].as_str().unwrap() {
                    "eth_call" => format!("0x{count:064x}"),
                    "eth_blockNumber" | "eth_getBalance" => format!("0x{count:x}"),
                    method => panic!("unexpected method {method}"),
                };
                Json(json!({"id":request["id"],"jsonrpc":"2.0","result":result}))
            }
        }),
    ))
    .await;
    let source = Counter::new(RootProvider::new_http(rpc.parse().unwrap()), Address::ZERO);
    let eth = source
        .clone()
        .with_cache(cache.clone(), &format!("{namespace}:eth"));
    let tron = source
        .with_address_format(AddressFormat::Tron)
        .with_cache(cache.clone(), &format!("{namespace}:tron"));
    let url = serve(
        routes::multi_router(
            "eth",
            HashMap::from([("eth".into(), eth), ("tron".into(), tron)]),
        )
        .unwrap(),
    )
    .await;
    let client = http_client();
    let account = Address::with_last_byte(1);
    let other = Address::with_last_byte(2);
    for (path, value) in [
        ("/block".to_owned(), 1),
        ("/chains/eth/block".to_owned(), 1),
        ("/chains/tron/block".to_owned(), 2),
        (format!("/balance/{account:#x}"), 3),
        (format!("/chains/eth/balance/{account:#x}"), 3),
        (format!("/balance/{other:#x}"), 4),
        (format!("/token-balance/{other:#x}/{account:#x}"), 5),
        (
            format!("/chains/eth/token-balance/{other:#x}/{account:#x}"),
            5,
        ),
        (format!("/token-balance/{account:#x}/{account:#x}"), 6),
        (format!("/token-balance/{account:#x}/{other:#x}"), 7),
        (
            "/chains/tron/balance/TJRabPrwbZy45sbavfcjinPJC18kjpRTv8".to_owned(),
            8,
        ),
        (
            "/chains/tron/balance/415CBDD86A2FA8DC4BDDD8A8F69DBA48572EEC07FB".to_owned(),
            8,
        ),
        ("/number".to_owned(), 9),
        ("/number".to_owned(), 10),
    ] {
        assert_response(
            &client,
            &url,
            &path,
            StatusCode::OK,
            json!(value.to_string()),
        )
        .await;
    }
    assert_eq!(calls.load(Ordering::Relaxed), 10);
    let failed = mock_counter(MockReply::RpcError, Address::ZERO)
        .await
        .with_cache(cache, &format!("{namespace}:eth"));
    let probe_url = start_api(failed.clone()).await;
    assert_response(&client, &probe_url, "/block", StatusCode::OK, json!("1")).await;
    assert_response(
        &client,
        &probe_url,
        "/ready",
        StatusCode::SERVICE_UNAVAILABLE,
        json!({"status":"unavailable"}),
    )
    .await;
    let metrics = scrape_metrics(&probe_url).await;
    assert!(
        metrics.contains(r#"rust_chain_cache_events_total{chain="default",event="hit"} 1"#),
        "{metrics}"
    );
    assert!(
        scrape_metrics(&url)
            .await
            .contains(r#"rust_chain_cache_events_total{chain="eth",event="miss"}"#)
    );
    assert!(failed.get_balance(Address::ZERO).await.is_err());
    assert_response(
        &client,
        &url,
        &format!("/balance/{:#x}", Address::ZERO),
        StatusCode::OK,
        json!("11"),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert_response(&client, &url, "/block", StatusCode::OK, json!("12")).await;
}

#[tokio::test]
async fn queries_wallet_token_transaction_and_block_on_the_selected_chain() {
    let account = Address::with_last_byte(1);
    let token = Address::with_last_byte(2);
    let mut counters = HashMap::new();
    for (chain, balance, height) in [("ethereum", U256::MAX, 123), ("polygon", U256::ZERO, 456)] {
        let provider = mock_provider(MockReply::Queries {
            account,
            token,
            balance,
            height,
        })
        .await;
        let counter = mock_counter(MockReply::HttpError, Address::ZERO)
            .await
            .with_fallbacks(vec![provider]);
        counters.insert(chain.to_owned(), counter);
    }
    let url = serve(routes::multi_router("ethereum", counters).unwrap()).await;
    let client = http_client();
    for (prefix, balance, height) in [
        ("", U256::MAX, 123),
        ("/chains/ethereum", U256::MAX, 123),
        ("/chains/polygon", U256::ZERO, 456),
    ] {
        for path in [
            format!("/balance/{account:#x}"),
            format!("/token-balance/{token:#x}/{account:#x}"),
        ] {
            assert_response(
                &client,
                &url,
                &format!("{prefix}{path}"),
                StatusCode::OK,
                json!(balance.to_string()),
            )
            .await;
        }
        assert_response(
            &client,
            &url,
            &format!("{prefix}/transaction/{TRANSACTION_HASH}"),
            StatusCode::OK,
            transaction_details(account, token),
        )
        .await;
        for height_path in [height.to_string(), "latest".to_owned()] {
            assert_response(
                &client,
                &url,
                &format!("{prefix}/block/{height_path}"),
                StatusCode::OK,
                block_details(height),
            )
            .await;
        }
    }
}

#[tokio::test]
async fn normalizes_tron_addresses_in_wallet_and_token_queries() {
    let account = AddressFormat::Tron
        .parse("TJRabPrwbZy45sbavfcjinPJC18kjpRTv8")
        .unwrap();
    let token = AddressFormat::Tron
        .parse("4142a1e39aefa49290f2b3f9ed688d7cecf86cd6e0")
        .unwrap();
    let counter = mock_counter(
        MockReply::Queries {
            account,
            token,
            balance: U256::from(12345),
            height: 123,
        },
        Address::ZERO,
    )
    .await
    .with_address_format(AddressFormat::Tron);
    let url =
        serve(routes::multi_router("tron", HashMap::from([("tron".to_owned(), counter)])).unwrap())
            .await;
    let client = http_client();
    for account_path in [
        "TJRabPrwbZy45sbavfcjinPJC18kjpRTv8",
        "415CBDD86A2FA8DC4BDDD8A8F69DBA48572EEC07FB",
        "0x5cbdd86a2fa8dc4bddd8a8f69dba48572eec07fb",
    ] {
        assert_response(
            &client,
            &url,
            &format!("/chains/tron/balance/{account_path}"),
            StatusCode::OK,
            json!("12345"),
        )
        .await;
        assert_response(&client, &url, &format!("/chains/tron/token-balance/4142a1e39aefa49290f2b3f9ed688d7cecf86cd6e0/{account_path}"),
            StatusCode::OK, json!("12345")).await;
    }
    assert_response(
        &client,
        &url,
        &format!("/chains/tron/transaction/{}", &TRANSACTION_HASH[2..]),
        StatusCode::OK,
        transaction_details(account, token),
    )
    .await;
}

#[tokio::test]
async fn validates_query_parameters_and_reports_missing_resources() {
    let account = Address::with_last_byte(1);
    let token = Address::with_last_byte(2);
    let counter = mock_counter(
        MockReply::Queries {
            account,
            token,
            balance: U256::ZERO,
            height: 123,
        },
        Address::ZERO,
    )
    .await;
    let url = serve(
        routes::multi_router(
            "ethereum",
            HashMap::from([("ethereum".to_owned(), counter)]),
        )
        .unwrap(),
    )
    .await;
    let client = http_client();
    for prefix in ["", "/chains/ethereum"] {
        for (path, code, message) in [
            (
                "/balance/invalid".to_owned(),
                "invalid_address",
                "Invalid blockchain address",
            ),
            (
                "/balance/TJRabPrwbZy45sbavfcjinPJC18kjpRTv8".to_owned(),
                "invalid_address",
                "Invalid blockchain address",
            ),
            (
                format!("/token-balance/invalid/{account:#x}"),
                "invalid_address",
                "Invalid blockchain address",
            ),
            (
                format!("/token-balance/{token:#x}/invalid"),
                "invalid_address",
                "Invalid blockchain address",
            ),
            (
                "/transaction/0x1234".to_owned(),
                "invalid_transaction_hash",
                "Invalid transaction hash",
            ),
            (
                "/block/-1".to_owned(),
                "invalid_block_height",
                "Use a non-negative decimal block height or latest",
            ),
            (
                "/block/18446744073709551616".to_owned(),
                "invalid_block_height",
                "Use a non-negative decimal block height or latest",
            ),
        ] {
            assert_response(
                &client,
                &url,
                &format!("{prefix}{path}"),
                StatusCode::BAD_REQUEST,
                json!({"code": code, "message": message}),
            )
            .await;
        }
        assert_response(
            &client,
            &url,
            &format!("{prefix}/transaction/{:#x}", alloy::primitives::B256::ZERO),
            StatusCode::NOT_FOUND,
            json!({"code":"transaction_not_found","message":"Transaction not found"}),
        )
        .await;
        assert_response(
            &client,
            &url,
            &format!("{prefix}/block/124"),
            StatusCode::NOT_FOUND,
            json!({"code":"block_not_found","message":"Block not found"}),
        )
        .await;
    }
    assert_response(
        &client,
        &url,
        &format!("/chains/missing/balance/{account:#x}"),
        StatusCode::NOT_FOUND,
        json!({"code":"chain_not_found","message":"Requested chain is not configured"}),
    )
    .await;
}

#[tokio::test]
async fn expanded_queries_preserve_rpc_error_and_timeout_responses() {
    let account = Address::with_last_byte(1);
    let token = Address::with_last_byte(2);
    let paths = [
        format!("/balance/{account:#x}"),
        format!("/token-balance/{token:#x}/{account:#x}"),
        format!("/transaction/{TRANSACTION_HASH}"),
        "/block/latest".to_owned(),
    ];
    let error_url = start_mock_api(MockReply::RpcError).await;
    let client = http_client();
    for path in &paths {
        assert_response(
            &client,
            &error_url,
            path,
            StatusCode::BAD_GATEWAY,
            json!({"code":"rpc_error","message":"Blockchain RPC request failed"}),
        )
        .await;
    }
    let stall_url = start_mock_api(MockReply::Stall).await;
    let body = json!({"code":"rpc_timeout","message":"Blockchain RPC request timed out"});
    tokio::join!(
        assert_response(
            &client,
            &stall_url,
            &paths[0],
            StatusCode::GATEWAY_TIMEOUT,
            body.clone()
        ),
        assert_response(
            &client,
            &stall_url,
            &paths[1],
            StatusCode::GATEWAY_TIMEOUT,
            body.clone()
        ),
        assert_response(
            &client,
            &stall_url,
            &paths[2],
            StatusCode::GATEWAY_TIMEOUT,
            body.clone()
        ),
        assert_response(
            &client,
            &stall_url,
            &paths[3],
            StatusCode::GATEWAY_TIMEOUT,
            body
        ),
    );
}

async fn assert_response(client: &Client, url: &str, path: &str, status: StatusCode, body: Value) {
    let response = client.get(format!("{url}{path}")).send().await.unwrap();
    assert_eq!(response.status(), status, "{path}");
    assert_eq!(
        response.headers()[CONTENT_TYPE],
        "application/json",
        "{path}"
    );
    assert_eq!(response.json::<Value>().await.unwrap(), body, "{path}");
}

#[tokio::test]
async fn uses_primary_rpc_when_available() {
    let contract = Address::with_last_byte(1);
    let primary = mock_counter(
        MockReply::Success {
            number: U256::from(10),
            block: 100,
            contract,
        },
        contract,
    )
    .await;
    let backup = mock_provider(MockReply::Success {
        number: U256::from(20),
        block: 200,
        contract,
    })
    .await;
    let url = start_api(primary.with_fallbacks(vec![backup])).await;
    let client = http_client();
    assert_response(&client, &url, "/number", StatusCode::OK, json!("10")).await;
    assert_response(&client, &url, "/block", StatusCode::OK, json!("100")).await;
}

#[tokio::test]
async fn fails_over_across_multiple_rpc_endpoints() {
    let contract = Address::with_last_byte(1);
    let counter = mock_counter(MockReply::HttpError, contract)
        .await
        .with_fallbacks(vec![
            mock_provider(MockReply::RpcError).await,
            mock_provider(MockReply::Success {
                number: U256::from(42),
                block: 123,
                contract,
            })
            .await,
        ]);
    let url = serve(
        routes::multi_router(
            "ethereum",
            HashMap::from([("ethereum".to_owned(), counter)]),
        )
        .unwrap(),
    )
    .await;
    let client = http_client();
    for path in ["/number", "/chains/ethereum/number"] {
        assert_response(&client, &url, path, StatusCode::OK, json!("42")).await;
    }
    for path in ["/block", "/chains/ethereum/block"] {
        assert_response(&client, &url, path, StatusCode::OK, json!("123")).await;
    }
}

#[tokio::test]
async fn fails_over_when_primary_rpc_stalls() {
    let contract = Address::with_last_byte(1);
    let counter = mock_counter(MockReply::Stall, contract)
        .await
        .with_fallbacks(vec![
            mock_provider(MockReply::Success {
                number: U256::from(42),
                block: 123,
                contract,
            })
            .await,
        ]);
    let url = start_api(counter).await;
    let client = http_client();
    let started = tokio::time::Instant::now();
    tokio::join!(
        assert_response(&client, &url, "/number", StatusCode::OK, json!("42")),
        assert_response(&client, &url, "/block", StatusCode::OK, json!("123")),
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    let metrics = scrape_metrics(&url).await;
    assert!(
        metrics.contains(
            r#"rust_chain_rpc_attempts_total{chain="default",endpoint="1",outcome="timeout"} 2"#
        ),
        "{metrics}"
    );
}

#[tokio::test]
async fn fails_over_when_contract_result_is_invalid() {
    let contract = Address::with_last_byte(1);
    let counter = mock_counter(MockReply::EmptyContractResult, contract)
        .await
        .with_fallbacks(vec![
            mock_provider(MockReply::Success {
                number: U256::from(42),
                block: 123,
                contract,
            })
            .await,
        ]);
    let url = start_api(counter).await;
    assert_response(&http_client(), &url, "/number", StatusCode::OK, json!("42")).await;
}

#[tokio::test]
async fn returns_bad_gateway_when_all_rpc_endpoints_fail() {
    let counter = mock_counter(MockReply::RpcError, Address::with_last_byte(1))
        .await
        .with_fallbacks(vec![mock_provider(MockReply::RpcError).await]);
    let url = start_api(counter).await;
    let client = http_client();
    let body = json!({ "code": "rpc_error", "message": "Blockchain RPC request failed" });
    for path in ["/number", "/block"] {
        assert_response(&client, &url, path, StatusCode::BAD_GATEWAY, body.clone()).await;
    }
}

#[tokio::test]
async fn keeps_one_deadline_when_all_rpc_endpoints_stall() {
    let counter = mock_counter(MockReply::Stall, Address::with_last_byte(1))
        .await
        .with_fallbacks(vec![mock_provider(MockReply::Stall).await]);
    let url = start_api(counter).await;
    let client = http_client();
    let started = tokio::time::Instant::now();
    let body = json!({ "code": "rpc_timeout", "message": "Blockchain RPC request timed out" });
    tokio::join!(
        assert_response(
            &client,
            &url,
            "/number",
            StatusCode::GATEWAY_TIMEOUT,
            body.clone()
        ),
        assert_response(&client, &url, "/block", StatusCode::GATEWAY_TIMEOUT, body),
    );
    assert!(started.elapsed() < Duration::from_secs(7));
}

#[tokio::test]
async fn returns_gateway_timeout_when_a_stalled_attempt_is_followed_by_an_rpc_error() {
    let counter = mock_counter(MockReply::Stall, Address::with_last_byte(1))
        .await
        .with_fallbacks(vec![mock_provider(MockReply::RpcError).await]);
    let url = start_api(counter).await;
    assert_response(
        &http_client(),
        &url,
        "/block",
        StatusCode::GATEWAY_TIMEOUT,
        json!({ "code": "rpc_timeout", "message": "Blockchain RPC request timed out" }),
    )
    .await;
}

#[tokio::test]
async fn returns_decimal_json_strings() {
    let url = start_mock_api(MockReply::Success {
        number: U256::MAX,
        block: 123,
        contract: Address::with_last_byte(1),
    })
    .await;
    let client = http_client();
    assert_response(
        &client,
        &url,
        "/number",
        StatusCode::OK,
        json!(U256::MAX.to_string()),
    )
    .await;
    assert_response(&client, &url, "/block", StatusCode::OK, json!("123")).await;
}

#[tokio::test]
async fn routes_each_chain_to_its_own_rpc_and_preserves_default_routes() {
    let mut counters = HashMap::new();
    for (name, number, block) in [
        ("ethereum", 1, 101),
        ("bsc", 2, 202),
        ("polygon", 3, 303),
        ("tron", 4, 404),
    ] {
        let contract = Address::with_last_byte(number);
        let counter = mock_counter(
            MockReply::Success {
                number: U256::from(number),
                block,
                contract,
            },
            contract,
        )
        .await;
        counters.insert(name.to_owned(), counter);
    }
    counters.insert(
        "unavailable".to_owned(),
        mock_counter(MockReply::RpcError, Address::ZERO).await,
    );
    let url = serve(routes::multi_router("bsc", counters).unwrap()).await;
    let client = http_client();

    for (name, number, block) in [
        ("ethereum", "1", "101"),
        ("bsc", "2", "202"),
        ("polygon", "3", "303"),
        ("tron", "4", "404"),
    ] {
        assert_response(
            &client,
            &url,
            &format!("/chains/{name}/number"),
            StatusCode::OK,
            json!(number),
        )
        .await;
        assert_response(
            &client,
            &url,
            &format!("/chains/{name}/block"),
            StatusCode::OK,
            json!(block),
        )
        .await;
    }
    assert_response(&client, &url, "/number", StatusCode::OK, json!("2")).await;
    assert_response(&client, &url, "/block", StatusCode::OK, json!("202")).await;
    assert_response(
        &client,
        &url,
        "/chains/missing/number",
        StatusCode::NOT_FOUND,
        json!({
            "code": "chain_not_found", "message": "Requested chain is not configured"
        }),
    )
    .await;
    assert_response(
        &client,
        &url,
        "/chains/unavailable/block",
        StatusCode::BAD_GATEWAY,
        json!({
            "code": "rpc_error", "message": "Blockchain RPC request failed"
        }),
    )
    .await;
    assert_response(
        &client,
        &url,
        "/chains/tron/block",
        StatusCode::OK,
        json!("404"),
    )
    .await;
}

#[tokio::test]
async fn returns_a_stable_502_for_rpc_errors() {
    let url = start_mock_api(MockReply::RpcError).await;
    let client = http_client();
    let body = json!({ "code": "rpc_error", "message": "Blockchain RPC request failed" });
    for path in ["/number", "/block"] {
        assert_response(&client, &url, path, StatusCode::BAD_GATEWAY, body.clone()).await;
    }
}

#[tokio::test]
async fn returns_502_for_an_empty_contract_result() {
    let url = start_mock_api(MockReply::EmptyContractResult).await;
    assert_response(
        &http_client(),
        &url,
        "/number",
        StatusCode::BAD_GATEWAY,
        json!({ "code": "rpc_error", "message": "Blockchain RPC request failed" }),
    )
    .await;
}

#[tokio::test]
async fn returns_a_stable_504_for_stalled_rpc_requests() {
    let counter = mock_counter(MockReply::Stall, Address::with_last_byte(1)).await;
    let counters = HashMap::from([("ethereum".to_owned(), counter)]);
    let url = serve(routes::multi_router("ethereum", counters).unwrap()).await;
    let client = http_client();
    let body = json!({ "code": "rpc_timeout", "message": "Blockchain RPC request timed out" });
    tokio::join!(
        assert_response(
            &client,
            &url,
            "/number",
            StatusCode::GATEWAY_TIMEOUT,
            body.clone()
        ),
        assert_response(
            &client,
            &url,
            "/block",
            StatusCode::GATEWAY_TIMEOUT,
            body.clone()
        ),
        assert_response(
            &client,
            &url,
            "/chains/ethereum/number",
            StatusCode::GATEWAY_TIMEOUT,
            body.clone()
        ),
        assert_response(
            &client,
            &url,
            "/chains/ethereum/block",
            StatusCode::GATEWAY_TIMEOUT,
            body
        ),
    );
}

fn deploy_contract(rpc_url: &str, sender: &str, contract: &str) -> Address {
    let output = Command::new("forge")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("contracts"))
        .args([
            "create",
            contract,
            "--rpc-url",
            rpc_url,
            "--from",
            sender,
            "--unlocked",
            "--broadcast",
            "--json",
        ])
        .output()
        .expect("could not run forge create");
    assert!(
        output.status.success(),
        "forge create failed: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let deployment: Value = serde_json::from_slice(&output.stdout).unwrap();
    serde_json::from_value(deployment["deployedTo"].clone()).unwrap()
}

#[tokio::test]
#[ignore = "requires Foundry's anvil and forge on PATH"]
async fn serves_deployed_counter_state_on_anvil() {
    let anvil = Anvil::new().spawn();
    let rpc_url = anvil.endpoint_url();
    let account = anvil.addresses()[0];
    let sender = format!("{account:#x}");
    let address = deploy_contract(rpc_url.as_str(), &sender, "src/Counter.sol:Counter");
    let token = deploy_contract(
        rpc_url.as_str(),
        &sender,
        "test/fixtures/BalanceToken.sol:BalanceToken",
    );
    let provider = RootProvider::new_http(rpc_url);
    let counter = Counter::new(provider.clone(), address);
    let url = start_api(counter.clone()).await;
    let client = http_client();

    assert_response(&client, &url, "/number", StatusCode::OK, json!("0")).await;
    let increment = counter.contract.increment().from(anvil.addresses()[0]);
    let receipt = increment.send().await.unwrap().get_receipt().await.unwrap();
    assert!(receipt.status());

    assert_response(&client, &url, "/number", StatusCode::OK, json!("1")).await;
    let latest_block = provider.get_block_number().await.unwrap();
    assert_eq!(Some(latest_block), receipt.block_number);
    assert_response(
        &client,
        &url,
        "/block",
        StatusCode::OK,
        json!(latest_block.to_string()),
    )
    .await;

    let fallback_counter = mock_counter(MockReply::HttpError, address)
        .await
        .with_fallbacks(vec![provider.clone()]);
    let fallback_url = start_api(fallback_counter).await;
    assert_response(
        &client,
        &fallback_url,
        "/number",
        StatusCode::OK,
        json!("1"),
    )
    .await;
    assert_response(
        &client,
        &fallback_url,
        "/block",
        StatusCode::OK,
        json!(latest_block.to_string()),
    )
    .await;

    let balance = provider.get_balance(account).await.unwrap();
    assert_response(
        &client,
        &fallback_url,
        &format!("/balance/{account:#x}"),
        StatusCode::OK,
        json!(balance.to_string()),
    )
    .await;
    assert_response(
        &client,
        &fallback_url,
        &format!("/token-balance/{token:#x}/{account:#x}"),
        StatusCode::OK,
        json!("123456789"),
    )
    .await;
    assert_response(
        &client,
        &fallback_url,
        &format!("/token-balance/{token:#x}/{:#x}", anvil.addresses()[1]),
        StatusCode::OK,
        json!("0"),
    )
    .await;

    let transaction = client
        .get(format!(
            "{fallback_url}/transaction/{:#x}",
            receipt.transaction_hash
        ))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(
        transaction["hash"],
        json!(format!("{:#x}", receipt.transaction_hash))
    );
    assert_eq!(transaction["from"], json!(sender));
    assert_eq!(transaction["to"], json!(format!("{address:#x}")));
    assert_eq!(
        transaction["blockNumber"],
        json!(format!("0x{latest_block:x}"))
    );
    let block = client
        .get(format!("{fallback_url}/block/{latest_block}"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(block["number"], json!(format!("0x{latest_block:x}")));
    assert_eq!(
        block["hash"],
        json!(format!("{:#x}", receipt.block_hash.unwrap()))
    );
    assert_eq!(
        block["transactions"],
        json!([format!("{:#x}", receipt.transaction_hash)])
    );
}
