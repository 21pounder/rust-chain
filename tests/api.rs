use std::{collections::HashMap, path::Path, process::Command, time::Duration};

use alloy::{
    node_bindings::Anvil,
    primitives::{Address, U256},
    providers::{Provider, RootProvider},
};
use axum::{Json, Router, extract::State, routing::post};
use reqwest::{Client, StatusCode, header::CONTENT_TYPE};
use rust_chain::{counter::Counter, routes};
use serde_json::{Value, json};
use tokio::net::TcpListener;

#[derive(Clone, Copy)]
enum MockReply {
    Success {
        number: U256,
        block: u64,
        contract: Address,
    },
    EmptyContractResult,
    HttpError,
    RpcError,
    Stall,
}

async fn serve(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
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

#[tokio::test]
#[ignore = "requires Foundry's anvil and forge on PATH"]
async fn serves_deployed_counter_state_on_anvil() {
    let anvil = Anvil::new().spawn();
    let rpc_url = anvil.endpoint_url();
    let sender = format!("{:#x}", anvil.addresses()[0]);
    let output = Command::new("forge")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("contracts"))
        .args([
            "create",
            "src/Counter.sol:Counter",
            "--rpc-url",
            rpc_url.as_str(),
            "--from",
            &sender,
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
    let address = serde_json::from_value(deployment["deployedTo"].clone()).unwrap();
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
        .with_fallbacks(vec![provider]);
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
}
