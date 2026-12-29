//! Процесс mihomo: запуск, управление через локальный порт и причины неудач.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Write};
use std::mem::zeroed;
use std::net::{Ipv4Addr, TcpListener};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::ptr::null;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use ureq::http::Response;
use ureq::{Agent, Body};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
use zzzvpn_core::config::{self, Endpoints, Mode};
use zzzvpn_core::failure::Failure;
use zzzvpn_core::server::Route;
use zzzvpn_core::{
    http, mihomo,
    probe::{Catalog, Outcome, Path},
    routing::Plan,
};

use crate::win::{check, install_dir};

/// Порт локального прокси; если он занят, берётся любой свободный.
const PREFERRED_PORT: u16 = 7890;

const START_TIMEOUT: Duration = Duration::from_secs(20);
const CONTROL_TIMEOUT: Duration = Duration::from_secs(10);
const STOP_TIMEOUT: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(100);

pub struct Core {
    child: Child,
    base: Value,
    running: Value,
    /// При закрытии завершает ядро, даже если службу принудительно остановили.
    _job: OwnedHandle,
    endpoints: Endpoints,
    problem: Arc<Mutex<Option<Failure>>>,
}

pub fn executable() -> io::Result<PathBuf> {
    Ok(install_dir()?.join("mihomo.exe"))
}

impl Core {
    pub fn start(
        route: &Route,
        mode: Mode,
        lan: bool,
        endpoint: Option<&crate::bootstrap::Endpoint>,
        plan: Option<&Plan>,
        catalog: &Catalog,
        routed: bool,
    ) -> Result<(Self, Option<crate::leak_guard::LeakGuard>), Failure> {
        let exe = executable().map_err(|_| Failure::DamagedInstallation)?;
        verify(&exe).map_err(|_| Failure::DamagedInstallation)?;
        let endpoints = free_endpoints().map_err(|_| Failure::CoreNotStarted)?;
        let mut config = config::build_route(route, mode, &endpoints, lan);
        let gate = if let Some(endpoint) = endpoint {
            if let Some(host) = &endpoint.host {
                config::pin(&mut config, host, &endpoint.ips);
            }
            Some(crate::leak_guard::LeakGuard::gate(endpoints.proxy_port).map_err(|_| Failure::LeakProtection)?)
        } else {
            None
        };
        catalog.attach(&mut config);
        let mut applied = config.clone();
        if let Some(plan) = plan {
            if routed {
                plan.apply_routed(&mut applied, route, plan.explicit_direct())
            } else {
                plan.apply(&mut applied, route)
            }
            .map_err(|_| Failure::Routing)?;
        }
        let mut core = Self::spawn(&exe, &applied.to_string(), endpoints).map_err(|_| Failure::CoreNotStarted)?;
        core.base = config;
        core.running = applied;
        Ok((core, gate))
    }

    pub fn direct_only(mode: Mode, plan: &Plan) -> Result<(Self, crate::leak_guard::LeakGuard), Failure> {
        let exe = executable().map_err(|_| Failure::DamagedInstallation)?;
        verify(&exe).map_err(|_| Failure::DamagedInstallation)?;
        let endpoints = free_endpoints().map_err(|_| Failure::CoreNotStarted)?;
        let config = plan.direct_only(mode, &endpoints).map_err(|_| Failure::Routing)?;
        let gate = crate::leak_guard::LeakGuard::gate(endpoints.proxy_port).map_err(|_| Failure::LeakProtection)?;
        let mut core = Self::spawn(&exe, &config.to_string(), endpoints).map_err(|_| Failure::CoreNotStarted)?;
        core.running = config;
        Ok((core, gate))
    }

    fn spawn(exe: &PathBuf, config: &str, endpoints: Endpoints) -> io::Result<Self> {
        let home = install_dir()?.join("data").join("core");
        fs::create_dir_all(&home)?;
        let job = kill_on_close_job()?;
        // Настройки с паролями передаются через стандартный ввод и не попадают на диск.
        let mut child = Command::new(exe)
            .arg("-d")
            .arg(&home)
            .args(["-f", "-"])
            .current_dir(&home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        // SAFETY: оба описателя действительны.
        check(unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) })?;
        if let Some(mut input) = child.stdin.take() {
            input.write_all(config.as_bytes())?;
        }
        let problem = Arc::default();
        if let Some(output) = child.stdout.take() {
            watch_messages(output, Arc::clone(&problem));
        }
        Ok(Self { child, base: Value::Null, running: Value::Null, _job: job, endpoints, problem })
    }

    pub fn proxy_port(&self) -> u16 {
        self.endpoints.proxy_port
    }

    pub fn on_exit(&self, notify: impl FnOnce() + Send + 'static) {
        use std::os::windows::io::AsHandle;
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};
        if let Ok(process) = self.child.as_handle().try_clone_to_owned() {
            thread::spawn(move || {
                // SAFETY: this thread owns only a duplicate process handle, never the job object.
                if unsafe { WaitForSingleObject(process.as_raw_handle(), INFINITE) } == WAIT_OBJECT_0 {
                    notify();
                }
            });
        }
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Последняя причина неудачи, о которой сообщило ядро.
    pub fn problem(&self) -> Option<Failure> {
        *lock(&self.problem)
    }

    pub fn wait_ready(&mut self, cancelled: &dyn Fn() -> bool) -> Result<(), Failure> {
        let agent = http::plain_agent(None, POLL * 5);
        let deadline = Instant::now() + START_TIMEOUT;
        while !cancelled() {
            if self.control(&agent, "version").is_ok() {
                return Ok(());
            }
            if !self.is_running() || Instant::now() > deadline {
                return Err(self.problem().unwrap_or(Failure::CoreNotStarted));
            }
            thread::sleep(POLL);
        }
        Ok(())
    }

    /// Туннель создан, а маршруты и DNS настроены.
    pub fn tunnel_ready(&self) -> bool {
        let agent = http::plain_agent(None, CONTROL_TIMEOUT);
        self.control(&agent, "configs")
            .and_then(|mut answer| answer.body_mut().read_json::<serde_json::Value>())
            .is_ok_and(|settings| settings["tun"]["enable"] == true)
    }

    /// Переключает работающее ядро на другой сервер. Туннель при этом не пересоздаётся.
    pub fn switch(
        &mut self,
        route: &Route,
        mode: Mode,
        lan: bool,
        plan: Option<&Plan>,
        catalog: &Catalog,
    ) -> Result<(), Failure> {
        let mut base = config::build_route(route, mode, &self.endpoints, lan);
        catalog.attach(&mut base);
        let mut config = base.clone();
        if let Some(plan) = plan {
            plan.apply(&mut config, route).map_err(|_| Failure::Routing)?;
        }
        self.replace(config)?;
        self.base = base;
        Ok(())
    }

    pub fn set_plan(&mut self, route: &Route, plan: Option<&Plan>, routed: bool) -> Result<(), Failure> {
        let mut config = self.base.clone();
        if let Some(plan) = plan {
            if routed { plan.apply_routed(&mut config, route, false) } else { plan.apply(&mut config, route) }
                .map_err(|_| Failure::Routing)?;
        }
        self.replace(config)
    }

    fn upload(&self, config: &Value) -> Result<(), Failure> {
        let agent = http::plain_agent(None, CONTROL_TIMEOUT);
        // The pinned core parses the complete payload before ApplyConfig.
        // Never set force, never pass a filesystem path.
        agent
            .put(self.url("configs"))
            .header("Authorization", self.authorization())
            .send_json(json!({"payload":config.to_string()}))
            .map_err(|e| match e {
                ureq::Error::StatusCode(_) => Failure::BadServer,
                _ => Failure::CoreNotStarted,
            })?;
        self.confirm(config)?;
        agent
            .delete(self.url("connections"))
            .header("Authorization", self.authorization())
            .call()
            .map_err(|_| Failure::CoreNotStarted)?;
        Ok(())
    }
    fn replace(&mut self, config: Value) -> Result<(), Failure> {
        if let Err(e) = self.upload(&config) {
            // A parser rejection leaves the previous config intact. A timeout
            // or an incomplete readback must be reconciled explicitly.
            if e != Failure::BadServer && self.upload(&self.running).is_err() {
                let _ = self.child.kill();
                return Err(Failure::CoreNotStarted);
            }
            return Err(e);
        }
        self.running = config;
        *lock(&self.problem) = None;
        Ok(())
    }
    pub fn confirm_current(&self) -> Result<(), Failure> {
        self.confirm(&self.running)
    }
    fn confirm(&self, config: &Value) -> Result<(), Failure> {
        let agent = http::plain_agent(None, CONTROL_TIMEOUT);
        let get = |endpoint: &str| {
            self.control(&agent, endpoint)
                .and_then(|mut response| response.body_mut().with_config().limit(2 << 20).read_json::<Value>())
                .map_err(|_| Failure::Routing)
        };
        if config["find-process-mode"] == "strict" {
            let actual = get("configs")?;
            if actual["find-process-mode"] != "strict" || actual["mode"] != "rule" {
                return Err(Failure::Routing);
            }
        }
        let rules = get("rules")?;
        let expected = config["rules"].as_array().ok_or(Failure::Routing)?;
        let actual = rules["rules"].as_array().ok_or(Failure::Routing)?;
        if !confirmed_rules(expected, actual) {
            return Err(Failure::Routing);
        }
        if let Some(definitions) = config["rule-providers"].as_object() {
            let live = get("providers/rules")?;
            for (name, set) in definitions {
                let Some(payload) = set["payload"].as_array() else { return Err(Failure::Routing) };
                if live["providers"][name]["ruleCount"].as_u64() != Some(payload.len() as u64) {
                    return Err(Failure::Routing);
                }
            }
        }
        Ok(())
    }
    pub fn measurement_only(catalog: &Catalog) -> Result<Self, Failure> {
        let exe = executable().map_err(|_| Failure::DamagedInstallation)?;
        verify(&exe).map_err(|_| Failure::DamagedInstallation)?;
        let ports = free_endpoints().map_err(|_| Failure::CoreNotStarted)?;
        let cfg = catalog.offline_config(&ports).ok_or(Failure::BadServer)?;
        let mut core = Self::spawn(&exe, &cfg.to_string(), ports).map_err(|_| Failure::CoreNotStarted)?;
        core.wait_ready(&|| false)?;
        Ok(core)
    }
    pub fn probe_api(&self) -> ProbeApi {
        ProbeApi { root: self.url("proxies"), auth: self.authorization() }
    }

    /// Останавливает ядро. Туннель сначала закрывается штатно, чтобы Windows сразу вернула маршруты.
    pub fn stop(mut self) {
        let agent = http::plain_agent(None, STOP_TIMEOUT);
        _ = agent
            .patch(self.url("configs"))
            .header("Authorization", self.authorization())
            .send_json(serde_json::json!({"tun": {"enable": false}}));
        _ = self.child.kill();
        _ = self.child.wait();
    }

    fn control(&self, agent: &Agent, path: &str) -> Result<Response<Body>, ureq::Error> {
        agent.get(self.url(path)).header("Authorization", self.authorization()).call()
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}:{}/{path}", Ipv4Addr::LOCALHOST, self.endpoints.control_port)
    }

    fn authorization(&self) -> String {
        format!("Bearer {}", self.endpoints.secret)
    }
}

/// Ядро запускается, только если это тот самый файл, с которым собрана программа.
pub fn verify(exe: &PathBuf) -> io::Result<()> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(exe)?, &mut hash)?;
    let hash: String = hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    if hash == mihomo::EXE_SHA256 { Ok(()) } else { Err(io::ErrorKind::InvalidData.into()) }
}

fn free_endpoints() -> io::Result<Endpoints> {
    let any = || TcpListener::bind((Ipv4Addr::LOCALHOST, 0));
    let proxy = TcpListener::bind((Ipv4Addr::LOCALHOST, PREFERRED_PORT)).or_else(|_| any())?;
    let control = any()?;
    let mut secret = [0u8; 32];
    getrandom::fill(&mut secret).map_err(io::Error::other)?;
    Ok(Endpoints {
        proxy_port: proxy.local_addr()?.port(),
        control_port: control.local_addr()?.port(),
        secret: secret.iter().map(|byte| format!("{byte:02x}")).collect(),
    })
}

/// Запоминает причину неудачи из сообщений ядра. Сами сообщения не сохраняются.
fn watch_messages(output: ChildStdout, problem: Arc<Mutex<Option<Failure>>>) {
    thread::spawn(move || {
        let mut lines = BufReader::new(output);
        let mut line = Vec::new();
        while lines.read_until(b'\n', &mut line).is_ok_and(|read| read > 0) {
            if let Some(failure) = Failure::from_core_message(&String::from_utf8_lossy(&line)) {
                let mut known = lock(&problem);
                // Точная причина важнее общей «сервер не отвечает».
                if !known.is_some_and(Failure::is_final) {
                    *known = Some(failure);
                }
            }
            line.clear();
        }
    });
}

pub(crate) fn kill_on_close_job() -> io::Result<OwnedHandle> {
    // SAFETY: структура ограничений живёт до конца вызова; описателем владеет OwnedHandle.
    unsafe {
        let job = CreateJobObjectW(null(), null());
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(job);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        check(SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        ))?;
        Ok(job)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
// Тест на настоящем ядре без регистрации службы, системного прокси и TUN.
#[test]
#[ignore = "set MIHOMO to the pinned Windows binary"]
fn loopback_proxy() {
    use std::io::Read;
    let exe = PathBuf::from(std::env::var_os("MIHOMO").expect("MIHOMO")).canonicalize().unwrap();
    verify(&exe).unwrap();
    let local = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = local.local_addr().unwrap();
    let server = zzzvpn_core::link::parse("ss://YWVzLTI1Ni1nY206cGFzcw@127.0.0.1:1/#local").unwrap();
    let endpoints = free_endpoints().unwrap();
    let config = config::build(&server, Mode::Proxy, &endpoints).to_string();
    let mut core = Core::spawn(&exe, &config, endpoints).unwrap();
    core.wait_ready(&|| false).unwrap();
    let origin = thread::spawn(move || {
        let (mut client, _) = local.accept().unwrap();
        client.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let mut buf = [0; 4096];
        assert!(client.read(&mut buf).unwrap() > 0);
        client.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 32768\r\n\r\n").unwrap();
        client.write_all(&[b'z'; 32768]).unwrap();
    });
    let agent = http::plain_agent(Some(core.proxy_port()), Duration::from_secs(4));
    let reply = http::get(&agent, &format!("http://{address}/"), "").unwrap();
    assert_eq!(reply.body.len(), 32768);
    origin.join().unwrap();
    core.stop();
}

fn confirmed_rules(expected: &[Value], actual: &[Value]) -> bool {
    actual.len() == expected.len()
        && actual.iter().zip(expected).all(|(got, row)| {
            let Some(rule) = row.as_str() else { return false };
            let rule = rule.strip_suffix(",no-resolve").unwrap_or(rule);
            let Some((head, target)) = rule.rsplit_once(',') else { return false };
            if got["proxy"] != target || got["extra"]["disabled"] == true {
                return false;
            }
            // A count and an action alone cannot distinguish an explicit
            // match from a wildcard. Compare the parsed kind and value too.
            let (kind, payload) = head.split_once(',').unwrap_or((head, ""));
            let expected_type = match kind {
                "MATCH" if head == "MATCH" => "Match",
                "DOMAIN" => "Domain",
                "DOMAIN-SUFFIX" => "DomainSuffix",
                "DOMAIN-REGEX" => "DomainRegex",
                "IP-CIDR" | "IP-CIDR6" => "IPCIDR",
                "RULE-SET" => "RuleSet",
                "PROCESS-PATH" => "ProcessPath",
                "PROCESS-PATH-REGEX" => "ProcessPathRegex",
                _ => return false,
            };
            got["type"] == expected_type && got["payload"] == payload
        })
}
#[derive(Clone)]
pub struct ProbeApi {
    root: String,
    auth: String,
}
impl ProbeApi {
    pub fn measure(&self, slot: usize, path: &Path) -> Outcome {
        let agent = http::plain_agent(None, Duration::from_secs(6));
        if let Some(name) = &path.entry {
            let select = format!("{}/test-in-{slot}", self.root);
            if agent.put(&select).header("Authorization", &self.auth).send_json(json!({"name":name})).is_err() {
                return Outcome::Unavailable;
            }
            let selected = agent
                .get(&select)
                .header("Authorization", &self.auth)
                .call()
                .and_then(|mut answer| answer.body_mut().with_config().limit(1 << 20).read_json::<Value>());
            if !selected.is_ok_and(|v| v["now"] == *name) {
                return Outcome::Unavailable;
            }
        }
        let url = format!("{}/{}/delay", self.root, path.test_name(slot));
        let result = agent
            .get(url)
            .header("Authorization", &self.auth)
            .query("timeout", "5000")
            .query("expected", "204")
            .query("url", zzzvpn_core::probe::DESTINATION)
            .call()
            .and_then(|mut answer| answer.body_mut().with_config().limit(4096).read_json::<Value>());
        match result {
            Ok(data) => data["delay"]
                .as_u64()
                .filter(|n| (1..=6000).contains(n))
                .map_or(Outcome::Unavailable, |n| Outcome::Measured(n as u32)),
            Err(ureq::Error::StatusCode(504) | ureq::Error::Timeout(_)) => Outcome::Timeout,
            Err(_) => Outcome::Unavailable,
        }
    }
}

#[test]
fn active_rules_need_full_ordered_readback() {
    let expected = [json!("RULE-SET,zzz-direct,DIRECT"), json!("MATCH,vpn"), json!("MATCH,REJECT")];
    let actual = [
        json!({"type":"RuleSet","payload":"zzz-direct","proxy":"DIRECT"}),
        json!({"type":"Match","payload":"","proxy":"vpn"}),
        json!({"type":"Match","payload":"","proxy":"REJECT"}),
    ];
    assert!(confirmed_rules(&expected, &actual));
    assert!(!confirmed_rules(&expected, &actual[1..]));
    let mut stale = actual.clone();
    stale[0]["type"] = json!("Match");
    assert!(!confirmed_rules(&expected, &stale));
    stale[0] = json!({"type":"RuleSet","payload":"zzz-direct","proxy":"DIRECT","extra":{"disabled":true}});
    assert!(!confirmed_rules(&expected, &stale));
    let mut reversed = actual.clone();
    reversed.swap(1, 2);
    assert!(!confirmed_rules(&expected, &reversed));
}

#[cfg(test)]
mod routed_tests;
