//! Databases and other services Forge can run locally, and how an app is pointed at them.

use crate::model::App;
use std::collections::BTreeMap;

pub struct Service {
    pub key: &'static str,
    pub image: &'static str,
    pub port: u16,
    pub data: &'static str,
    pub memory: &'static str,
    /// Runs inside the container; success means ready.
    pub ready: &'static [&'static str],
    pub command: &'static [&'static str],
}

pub const USER: &str = "forge";
pub const DATABASE: &str = "app";

pub const ALL: &[Service] = &[
    Service {
        key: "postgres",
        image: "pgvector/pgvector:pg17",
        port: 5432,
        data: "/var/lib/postgresql/data",
        memory: "2g",
        ready: &["pg_isready", "-h", "127.0.0.1", "-U", USER, "-d", DATABASE],
        // Accepts TLS and plain connections: apps built for a cloud database often insist on TLS.
        command: &["postgres", "-c", "ssl=on", "-c", "ssl_cert_file=/etc/ssl/certs/ssl-cert-snakeoil.pem", "-c", "ssl_key_file=/etc/ssl/private/ssl-cert-snakeoil.key"],
    },
    Service {
        key: "redis",
        image: "valkey/valkey:8.1-alpine",
        port: 6379,
        data: "/data",
        memory: "512m",
        ready: &["valkey-cli", "ping"],
        command: &["valkey-server", "--appendonly", "yes", "--maxmemory-policy", "noeviction"],
    },
    Service {
        key: "mongo",
        image: "mongo:8",
        port: 27017,
        data: "/data/db",
        memory: "1g",
        ready: &["mongosh", "--quiet", "--eval", "db.adminCommand('ping').ok"],
        command: &[],
    },
    Service {
        key: "mysql",
        image: "mysql:8.4",
        port: 3306,
        data: "/var/lib/mysql",
        memory: "1g",
        ready: &["sh", "-c", "MYSQL_PWD=$MYSQL_PASSWORD mysql -h 127.0.0.1 -u $MYSQL_USER -e 'select 1' $MYSQL_DATABASE"],
        command: &[],
    },
    Service {
        key: "opensearch",
        image: "opensearchproject/opensearch:2.19.1",
        port: 9200,
        data: "/usr/share/opensearch/data",
        memory: "2g",
        ready: &["curl", "-sf", "http://127.0.0.1:9200/_cluster/health"],
        command: &[],
    },
    // The last LocalStack that runs without an account.
    Service {
        key: "aws",
        image: "localstack/localstack:4.9",
        port: 4566,
        data: "/var/lib/localstack",
        memory: "2g",
        ready: &["curl", "-sf", "http://127.0.0.1:4566/_localstack/health"],
        command: &[],
    },
    Service {
        key: "mail",
        image: "axllent/mailpit:v1.31",
        port: 1025,
        data: "/data",
        memory: "256m",
        ready: &["/mailpit", "readyz"],
        command: &[],
    },
];

pub fn get(key: &str) -> Option<&'static Service> {
    ALL.iter().find(|s| s.key == key)
}

/// Services whose content migrations and seeds change.
pub fn is_database(key: &str) -> bool {
    matches!(key, "postgres" | "mysql" | "mongo")
}

pub fn container_env(key: &str, password: &str) -> BTreeMap<String, String> {
    let pairs: Vec<(&str, &str)> = match key {
        "postgres" => vec![("POSTGRES_USER", USER), ("POSTGRES_PASSWORD", password), ("POSTGRES_DB", DATABASE)],
        "mysql" => vec![("MYSQL_USER", USER), ("MYSQL_PASSWORD", password), ("MYSQL_DATABASE", DATABASE), ("MYSQL_RANDOM_ROOT_PASSWORD", "yes")],
        "opensearch" => vec![
            ("discovery.type", "single-node"),
            ("DISABLE_SECURITY_PLUGIN", "true"),
            ("DISABLE_INSTALL_DEMO_CONFIG", "true"),
            ("OPENSEARCH_JAVA_OPTS", "-Xms768m -Xmx768m"),
        ],
        "aws" => vec![("PERSISTENCE", "1")],
        _ => vec![],
    };
    pairs.into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// Which service a variable talks about, judged by its name.
fn owner(name: &str, needs: &[String]) -> Option<&'static str> {
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    let needed = |key: &str| needs.iter().any(|n| n == key);
    if has(&["SOCKET", "BUCKET"]) {
        None
    } else if has(&["REDIS", "VALKEY"]) {
        Some("redis")
    } else if has(&["MONGO"]) {
        Some("mongo")
    } else if has(&["ELASTICSEARCH", "OPENSEARCH"]) {
        Some("opensearch")
    } else if has(&["MYSQL", "MARIADB"]) {
        Some("mysql")
    } else if has(&["POSTGRES"]) || name.starts_with("PG") {
        Some("postgres")
    } else if has(&["SMTP", "MAIL_HOST", "MAIL_PORT"]) {
        Some("mail")
    } else if has(&["DATABASE"]) || name.starts_with("DB_") {
        ["postgres", "mysql", "mongo"].into_iter().find(|k| needed(k))
    } else {
        None
    }
}

/// The service an address belongs to, judged by the address itself: `postgres://`, `mongodb+srv://`, …
fn scheme_owner(value: &str) -> Option<&'static str> {
    let scheme = value.split_once("://")?.0.to_lowercase();
    Some(match scheme.trim_start_matches("jdbc:").split('+').next()? {
        "postgres" | "postgresql" => "postgres",
        "mysql" | "mariadb" => "mysql",
        "mongodb" => "mongo",
        "redis" | "rediss" | "valkey" | "valkeys" => "redis",
        _ => return None,
    })
}

/// True when an address or host name leads to another computer. Names without a dot are other containers.
fn far(value: &str) -> bool {
    let rest = value.split_once("://").map_or(value, |(_, r)| r).split('?').next().unwrap_or_default();
    // A password may hold a slash, so the login goes first.
    let hosts = rest.rsplit_once('@').map_or(rest, |(_, h)| h).split('/').next().unwrap_or_default();
    hosts.split(',').any(|host| {
        if host.starts_with('[') {
            return !host.starts_with("[::1]");
        }
        let host = host.split(':').next().unwrap_or_default().to_lowercase();
        host.contains('.') && !host.starts_with("127.") && host != "0.0.0.0" && host != "host.docker.internal" && !host.ends_with(".localhost") && !host.ends_with("localhost.localstack.cloud")
    })
}

/// Variables that lead to a database on another computer, also when nothing says that the app needs one.
pub fn foreign_databases(values: &BTreeMap<String, String>, tunnels: &[u16]) -> Vec<String> {
    let about = |name: &str| ["POSTGRES", "MYSQL", "MARIADB", "MONGO", "DATABASE", "_DB_"].iter().any(|w| name.contains(w)) || name.starts_with("DB_") || name.starts_with("PG");
    let tunnelled = |value: &str| tunnels.iter().any(|p| value == p.to_string() || value.split(['/', '@', ',']).any(|part| part.ends_with(&format!(":{p}"))));
    values
        .iter()
        .filter(|(name, value)| match scheme_owner(value) {
            Some(key) => is_database(key) && (far(value) || tunnelled(value)),
            None => about(name) && ((["HOST", "HOSTNAME", "HOST_RO", "SERVER", "ENDPOINT", "DNS_NAME"].iter().any(|w| name.ends_with(w)) && far(value)) || (name.contains("PORT") && tunnelled(value))),
        })
        .map(|(name, _)| name.clone())
        .collect()
}

fn real_aws_key(values: &BTreeMap<String, String>) -> bool {
    values.get("AWS_ACCESS_KEY_ID").is_some_and(|k| (k.starts_with("AKIA") || k.starts_with("ASIA")) && !k.ends_with("EXAMPLE"))
}

/// Variables that lead to somebody's real data. A public link must never open these.
pub fn real_systems(values: &BTreeMap<String, String>, tunnels: &[u16]) -> Vec<String> {
    let mut out = foreign_databases(values, tunnels);
    out.extend(values.iter().filter(|(_, v)| scheme_owner(v) == Some("redis") && far(v)).map(|(k, _)| k.clone()));
    if real_aws_key(values) {
        out.push("AWS_ACCESS_KEY_ID".into());
    }
    out
}

/// The value a variable needs for the app to use a local service. `old` shows the shape the app expects:
/// a bare host, host:port or a full address. None: the variable is not about a local service.
fn local_value(name: &str, old: &str, local: &[String], needs: &[String], password: &str) -> Option<String> {
    let by_address = scheme_owner(old);
    let key = by_address.or_else(|| owner(name, needs)).filter(|k| local.iter().any(|l| l == k))?;
    let port = get(key)?.port;
    let ends = |words: &[&str]| words.iter().any(|w| name.ends_with(w) || [format!("{w}_RO"), format!("{w}_READ")].iter().any(|x| name.ends_with(x.as_str())));
    let sql = matches!(key, "postgres" | "mysql");
    let url = match key {
        "postgres" => format!("postgresql://{USER}:{password}@localhost:{port}/{DATABASE}"),
        "mysql" => format!("mysql://{USER}:{password}@localhost:{port}/{DATABASE}"),
        "mongo" => format!("mongodb://localhost:{port}/{DATABASE}"),
        "redis" => format!("redis://localhost:{port}"),
        "mail" => format!("smtp://localhost:{port}"),
        _ => format!("http://localhost:{port}"),
    };
    let url = match old.split_once("://") {
        // Python names its driver there: postgresql+asyncpg://
        Some((scheme, _)) if sql && scheme.contains('+') => format!("{scheme}://{}", url.split_once("://").map_or("", |(_, r)| r)),
        _ => url,
    };
    if by_address.is_some() {
        return Some(url);
    }
    let address = || {
        if old.contains("://") {
            url.clone()
        } else if old.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok()) {
            format!("localhost:{port}")
        } else if old.is_empty() && !name.ends_with("HOST") {
            url.clone()
        } else {
            "localhost".into()
        }
    };
    if key == "redis" && ends(&["_USER_ID", "_CACHE_NAME", "_AUTH_TOKEN"]) {
        // Cloud caches sign in with an account; the local one has none.
        Some(String::new())
    } else if key == "redis" && ends(&["_IAM_AUTH", "_SERVERLESS"]) {
        Some("false".into())
    } else if ends(&["PORT"]) {
        Some(port.to_string())
    } else if ends(&["PASSWORD", "PASS", "PWD"]) {
        Some(if sql { password.into() } else { String::new() })
    } else if ends(&["USER", "USERNAME"]) {
        Some(if sql { USER.into() } else { String::new() })
    } else if ends(&["TLS", "SSL"]) {
        Some("false".into())
    } else if sql && ends(&["_NAME", "_DB", "PGDATABASE", "_DATABASE"]) && !name.ends_with("DNS_NAME") {
        Some(DATABASE.into())
    } else if ends(&["URL", "URI", "HOST", "DNS_NAME", "NODE", "ENDPOINT", "HOSTNAME", "DSN"]) {
        Some(address())
    } else {
        None
    }
}

/// True when the variables send the app to this service on another computer.
pub fn is_elsewhere(key: &str, values: &BTreeMap<String, String>, needs: &[String]) -> bool {
    if key == "aws" {
        return real_aws_key(values);
    }
    values.iter().any(|(name, value)| {
        let address = ["URL", "URI", "HOST", "DNS_NAME", "NODE", "ENDPOINT", "DSN"].iter().any(|w| name.ends_with(w));
        far(value) && (scheme_owner(value) == Some(key) || (address && owner(name, needs) == Some(key)))
    })
}

/// True when a variable about this service names this port on localhost, which then belongs to a tunnel.
pub fn uses_port(key: &str, values: &BTreeMap<String, String>, needs: &[String], port: u16) -> bool {
    values.iter().any(|(name, value)| owner(name, needs) == Some(key) && (value == &port.to_string() || value.split(['/', '@', ',']).any(|part| part.ends_with(&format!(":{port}")))))
}

/// Points an app's variables at the services that run locally in this environment.
pub fn use_local(app: &App, values: &mut BTreeMap<String, String>, local: &[String], password: &str) {
    // The examples come with the repository, so one of them could be called PATH and change Docker itself.
    let examples = app.example.iter().filter(|(k, _)| !values.contains_key(*k) && crate::model::check_variable(k).is_ok());
    let names: Vec<(String, String)> = examples.chain(values.iter()).map(|(k, v)| (k.clone(), v.clone())).collect();
    for (name, old) in names {
        if let Some(value) = local_value(&name, &old, local, &app.needs, password) {
            values.insert(name, value);
        }
    }
    if local.iter().any(|k| k == "aws") {
        // Some AWS libraries ignore the local address; with these keys the real AWS refuses them.
        values.insert("AWS_ACCESS_KEY_ID".into(), "test".into());
        values.insert("AWS_SECRET_ACCESS_KEY".into(), "test".into());
        values.remove("AWS_SESSION_TOKEN");
    }
    let mut add = |name: &str, value: String| {
        values.entry(name.into()).or_insert(value);
    };
    for key in local.iter().filter(|k| app.needs.contains(k)) {
        match key.as_str() {
            "postgres" => add("DATABASE_URL", format!("postgresql://{USER}:{password}@localhost:5432/{DATABASE}")),
            "mysql" => add("DATABASE_URL", format!("mysql://{USER}:{password}@localhost:3306/{DATABASE}")),
            "mongo" => add("MONGODB_URI", format!("mongodb://localhost:27017/{DATABASE}")),
            "redis" => add("REDIS_URL", "redis://localhost:6379".into()),
            "opensearch" => add("OPENSEARCH_URL", "http://localhost:9200".into()),
            "aws" => {
                add("AWS_ENDPOINT_URL", "http://localhost:4566".into());
                // Bucket names go in front of this address, and it answers for all of them on localhost.
                add("AWS_ENDPOINT_URL_S3", "http://s3.localhost.localstack.cloud:4566".into());
                add("AWS_REGION", "us-east-1".into());
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn local_services_replace_connections_and_keep_the_shape() {
        let needs = ["postgres", "redis", "opensearch"].map(String::from).to_vec();
        let app = App { needs: needs.clone(), example: map(&[("POSTGRES_DB_HOST_RO", "127.0.0.1")]), ..Default::default() };
        let mut v = map(&[
            ("POSTGRES_DB_HOST", "prod.example.com"),
            ("POSTGRES_DB_PORT_RO", "5431"),
            ("POSTGRES_DB_USER", "galaxy"),
            ("POSTGRES_DB_PASS", "real"),
            ("POSTGRES_DB_NAME", "galaxy"),
            ("DB_SOCKET_PORT", "5001"),
            ("ELASTICACHE_REDIS_URL", "cache.example.com"),
            ("CACHE_REDIS", "x"),
            ("REDIS_TLS", "true"),
            ("ELASTICSEARCH_DNS_NAME", "https://es.example.com"),
            ("ELASTICSEARCH_INDEX_NAME", "sandbox"),
            ("API_KEY", "keep"),
        ]);
        use_local(&app, &mut v, &needs, "pw");
        assert_eq!(v["POSTGRES_DB_HOST"], "localhost");
        assert_eq!(v["POSTGRES_DB_HOST_RO"], "localhost");
        assert_eq!(v["POSTGRES_DB_PORT_RO"], "5432");
        assert_eq!(v["POSTGRES_DB_USER"], "forge");
        assert_eq!(v["POSTGRES_DB_PASS"], "pw");
        assert_eq!(v["POSTGRES_DB_NAME"], "app");
        assert_eq!(v["DB_SOCKET_PORT"], "5001");
        assert_eq!(v["ELASTICACHE_REDIS_URL"], "localhost");
        assert_eq!(v["REDIS_TLS"], "false");
        assert_eq!(v["ELASTICSEARCH_DNS_NAME"], "http://localhost:9200");
        assert_eq!(v["ELASTICSEARCH_INDEX_NAME"], "sandbox");
        assert_eq!(v["API_KEY"], "keep");
    }

    #[test]
    fn an_example_never_changes_docker_itself() {
        let example = map(&[("PATH", "postgres://a"), ("LD_PRELOAD", "postgres+/evil.so://a"), ("DOCKER_HOST", "redis://a"), ("DIRECT_URL", "postgres://a")]);
        let app = App { needs: vec!["postgres".into(), "redis".into()], example, ..Default::default() };
        let mut v = BTreeMap::new();
        use_local(&app, &mut v, &["postgres".into(), "redis".into()], "pw");
        assert_eq!(v.into_keys().collect::<Vec<_>>(), ["DATABASE_URL", "DIRECT_URL", "REDIS_URL"]);
    }

    #[test]
    fn remote_services_are_left_alone() {
        let app = App { needs: vec!["postgres".into(), "redis".into()], ..Default::default() };
        let mut v = map(&[("DATABASE_URL", "postgresql://real"), ("REDIS_URL", "redis://real:1")]);
        use_local(&app, &mut v, &["redis".into()], "pw");
        assert_eq!(v["DATABASE_URL"], "postgresql://real");
        assert_eq!(v["REDIS_URL"], "redis://localhost:6379");
    }

    #[test]
    fn addresses_are_recognised_whatever_the_variable_is_called() {
        let v = map(&[("DIRECT_URL", "postgres://u:p/w@db.example.com:5432/x?a=b.c"), ("WAREHOUSE", "mongodb+srv://u:p@c.mongodb.net/x"), ("NEAR", "postgres://u:p@db:5432/x"), ("HERE", "mysql://u:p@127.0.0.1/x"), ("TUNNEL", "postgres://u:p@localhost:5433/x"), ("MY_DB_HOST", "db.example.com"), ("API_URL", "https://api.example.com")]);
        assert_eq!(foreign_databases(&v, &[5433]), ["DIRECT_URL", "MY_DB_HOST", "TUNNEL", "WAREHOUSE"]);
        assert!(is_elsewhere("postgres", &v, &[]));
        assert!(!is_elsewhere("mysql", &v, &[]));
        let app = App { needs: vec!["postgres".into()], ..Default::default() };
        let mut v = map(&[("DIRECT_URL", "postgres://u:p@db.example.com/x"), ("ASYNC", "postgresql+asyncpg://u:p@db.example.com/x")]);
        use_local(&app, &mut v, &["postgres".into()], "pw");
        assert_eq!(v["DIRECT_URL"], "postgresql://forge:pw@localhost:5432/app");
        assert_eq!(v["ASYNC"], "postgresql+asyncpg://forge:pw@localhost:5432/app");
        assert!(foreign_databases(&v, &[]).is_empty());
    }

    #[test]
    fn real_aws_keys_are_real_aws_and_never_reach_the_local_one() {
        let mut v = map(&[("AWS_ACCESS_KEY_ID", &format!("AKIA{}", "X".repeat(16))), ("AWS_SESSION_TOKEN", "t")]);
        assert!(is_elsewhere("aws", &v, &[]));
        use_local(&App { needs: vec!["aws".into()], ..Default::default() }, &mut v, &["aws".into()], "pw");
        assert_eq!((v["AWS_ACCESS_KEY_ID"].as_str(), v.contains_key("AWS_SESSION_TOKEN")), ("test", false));
    }

    #[test]
    fn a_local_cache_needs_no_cloud_sign_in() {
        let app = App { needs: vec!["redis".into()], ..Default::default() };
        let mut v: BTreeMap<String, String> = [("VALKEY_HOST", "x.cache.amazonaws.com"), ("VALKEY_USER_ID", "u"), ("VALKEY_CACHE_NAME", "c"), ("VALKEY_KEY_PREFIX", "p:")].map(|(k, v)| (k.into(), v.into())).into();
        use_local(&app, &mut v, &["redis".to_string()], "pw");
        assert_eq!((v["VALKEY_HOST"].as_str(), v["VALKEY_USER_ID"].as_str(), v["VALKEY_CACHE_NAME"].as_str(), v["VALKEY_KEY_PREFIX"].as_str()), ("localhost", "", "", "p:"));
    }
}
