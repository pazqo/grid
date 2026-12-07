//! Peer catalog expiry across routing, metrics, and operator status.

#[cfg(test)]
mod tests {
    use std::{
        collections::HashSet,
        time::{Duration, Instant},
    };

    use clap::Parser as _;
    use operator::{
        cli::Cli,
        crd::inference_provider::ConditionStatus,
        metrics,
        peer_reach::PeerReach,
        site_providers::{PeerProviders, WireProvider},
    };

    #[test]
    fn silent_peer_is_withdrawn_and_observable_until_catalog_recovery() -> Result<(), Box<dyn std::error::Error>> {
        let settings = Cli::try_parse_from(["grid-operator", "--signals-peer-catalog-ttl-secs", "45"])?;
        let ttl = Duration::from_secs(settings.signals.peer_catalog_ttl_secs);
        let peers = PeerProviders::default();
        for site in ["east", "west"] {
            let provider: WireProvider = serde_json::from_value(serde_json::json!({
                "networkId": "net", "providerId": site, "routingCluster": site,
                "models": ["old-model"], "capacityWeight": 1, "phase": "Available", "revision": 1
            }))?;
            peers.replace(site, vec![provider]);
        }
        let now = Instant::now();
        peers.confirm("west", now + Duration::from_secs(30));
        peers.expire(now + ttl, ttl);
        let routes = peers.remote_for("net", &HashSet::new());
        assert_eq!(routes.len(), 1, "the silent peer must leave the routing snapshot");
        assert_eq!(routes.first().map(|provider| provider.site_id.as_str()), Some("west"));
        let exported = String::from_utf8(metrics::encode_metrics())?;
        assert!(
            exported.contains("grid_peer_catalog_expired{peer=\"east\"} 1"),
            "{exported}"
        );
        assert!(
            exported.contains("grid_peer_catalog_expired{peer=\"west\"} 0"),
            "{exported}"
        );
        let status = PeerReach::catalogs(["east", "west"], &peers.verdicts());
        let condition = status
            .condition(&[], "2026-12-07T00:00:00Z", None)
            .unwrap_or_else(|| std::process::abort());
        assert_eq!(condition.status, ConditionStatus::False);
        assert!(condition.message.contains("expired catalogs: east"));

        peers.replace("east", Vec::new());
        assert!(peers.holds("east"), "an empty recovery catalog confirms the withdrawal");
        let restored_routes = peers.remote_for("net", &HashSet::new());
        assert_eq!(
            restored_routes.len(),
            1,
            "recovery must not restore models removed by the peer"
        );
        let restored_status = PeerReach::catalogs(["east", "west"], &peers.verdicts());
        let restored_condition = restored_status
            .condition(&[], "2026-12-07T00:01:00Z", None)
            .unwrap_or_else(|| std::process::abort());
        assert_eq!(restored_condition.status, ConditionStatus::True);
        let restored_metrics = String::from_utf8(metrics::encode_metrics())?;
        assert!(
            restored_metrics.contains("grid_peer_catalog_expired{peer=\"east\"} 0"),
            "{restored_metrics}"
        );
        metrics::forget_peer("east");
        let forgotten_metrics = String::from_utf8(metrics::encode_metrics())?;
        assert!(
            !forgotten_metrics.contains("grid_peer_catalog_expired{peer=\"east\"}"),
            "forgotten peer metrics are removed"
        );
        Ok(())
    }
}
