//! Two controllers, one lease, each on its own link to one fake API server and on a clock the tests
//! move.

use super::*;
use crate::config::tests::sample;
use crate::kube::FakeKube;
use crate::reconcile::Controller;
use crate::spec::object_name;

#[derive(Clone)]
struct Time(Arc<Mutex<Instant>>);

impl Time {
    fn new() -> Self {
        Time(Arc::new(Mutex::new(Instant::now())))
    }
    fn now(&self) -> Instant {
        *self.0.lock().unwrap()
    }
    fn pass(&self, d: Duration) {
        *self.0.lock().unwrap() += d;
    }
    fn clock(&self) -> Clock {
        let t = self.clone();
        Arc::new(move || t.now())
    }
}

/// What a link does with one call: time before the server acts, time before the answer, and whether
/// the request and the answer arrive.
type Trip = (Duration, Duration, bool, bool);

/// One controller's link to the API server.
struct Link {
    server: Arc<FakeKube>,
    time: Time,
    trip: Box<dyn Fn() -> Trip + Send + Sync>,
    /// What the others do while a call is on its way, there and back.
    meanwhile: Box<dyn Fn() + Send + Sync>,
    /// Called when a write takes effect.
    effect: Box<dyn Fn(Resource) + Send + Sync>,
}

impl Link {
    fn call<T>(
        &self,
        write: Option<Resource>,
        f: impl FnOnce() -> Result<T, KubeError>,
    ) -> Result<T, KubeError> {
        let (there, back, sent, answered) = (self.trip)();
        let start = self.time.now();
        // the client gives a call up after CALL, whatever it was waiting for
        let given_up = || self.time.now() - start > CALL;
        self.time.pass(there);
        (self.meanwhile)();
        let lost = Err(KubeError::new(None, "no answer"));
        if !sent || given_up() {
            return lost;
        }
        let r = f();
        if let (Some(r), true) = (write, r.is_ok()) {
            (self.effect)(r);
        }
        (self.meanwhile)();
        self.time.pass(back);
        if answered && !given_up() { r } else { lost }
    }
}

impl Kube for Link {
    fn list(&self, r: Resource, s: Option<&str>) -> Result<Vec<Value>, KubeError> {
        self.call(None, || self.server.list(r, s))
    }
    fn get(&self, r: Resource, n: &str) -> Result<Option<Value>, KubeError> {
        self.call(None, || self.server.get(r, n))
    }
    fn create(&self, r: Resource, b: &Value) -> Result<Value, KubeError> {
        self.call(Some(r), || self.server.create(r, b))
    }
    fn update(&self, r: Resource, n: &str, b: &Value) -> Result<Value, KubeError> {
        self.call(Some(r), || self.server.update(r, n, b))
    }
    fn apply(&self, r: Resource, n: &str, b: &Value) -> Result<Value, KubeError> {
        self.call(Some(r), || self.server.apply(r, n, b))
    }
    fn apply_status(&self, r: Resource, n: &str, b: &Value) -> Result<Value, KubeError> {
        self.call(Some(r), || self.server.apply_status(r, n, b))
    }
    fn delete(&self, r: Resource, n: &str) -> Result<bool, KubeError> {
        self.call(Some(r), || self.server.delete(r, n))
    }
}

struct Replica {
    leader: Arc<Leader>,
    ctl: Arc<Controller>,
    /// The link is up.
    up: Arc<AtomicBool>,
}

const HANDOVER: Duration = Duration::from_secs(45);

fn replica(server: &Arc<FakeKube>, time: &Time, identity: &str) -> Replica {
    let up = Arc::new(AtomicBool::new(true));
    let u = Arc::clone(&up);
    let link: Arc<dyn Kube> = Arc::new(Link {
        server: Arc::clone(server),
        time: time.clone(),
        trip: Box::new(move || {
            let up = u.load(Ordering::SeqCst);
            (Duration::ZERO, Duration::ZERO, up, up)
        }),
        meanwhile: Box::new(|| {}),
        effect: Box::new(|_| {}),
    });
    let leader = Leader::new(Arc::clone(&link), "bi", "ctl", identity, time.clock());
    let trusted = vec!["10.244.0.0/16".into()];
    let ctl = Controller::elected(sample(), link, trusted, Arc::clone(&leader), HANDOVER);
    Replica { leader, ctl, up }
}

fn two() -> (Arc<FakeKube>, Time, Replica, Replica) {
    let server = Arc::new(FakeKube::new());
    let time = Time::new();
    let a = replica(&server, &time, "a");
    let b = replica(&server, &time, "b");
    (server, time, a, b)
}

fn workspace(server: &FakeKube, name: &str) {
    let spec = json!({"idleTimeoutSeconds": 60});
    let o = json!({"metadata": {"name": name}, "spec": spec});
    server.create(Resource::Workspace, &o).unwrap();
}

fn replicas(server: &FakeKube, name: &str) -> Option<u64> {
    server
        .object(Resource::Deployment, &object_name(name))?
        .pointer("/spec/replicas")?
        .as_u64()
}

#[test]
fn a_standby_takes_over_from_a_killed_leader() {
    let (server, time, a, b) = two();
    workspace(&server, "sales");
    assert_eq!(a.leader.step(), Step::Leading);
    assert_eq!(b.leader.step(), Step::Standby);
    a.ctl.reconcile_all(time.now(), 0).unwrap();
    a.ctl.set_awake("sales", true).unwrap();
    assert!(a.ctl.is_ready() && !b.ctl.is_ready() && !b.ctl.serves());
    // the standby changes nothing, however it is asked
    server.take_calls();
    assert!(b.ctl.reconcile_all(time.now(), 0).is_err());
    assert!(b.ctl.set_awake("sales", false).is_err());
    assert!(b.ctl.kube.delete(Resource::Workspace, "sales").is_err());
    assert_eq!(server.take_calls(), Vec::<String>::new());

    // renewed for longer than one lease: nothing changes hands
    for _ in 0..20 {
        time.pass(RENEW);
        assert_eq!(a.leader.step(), Step::Leading);
        assert_eq!(b.leader.step(), Step::Standby);
    }
    // `a` is killed. Its lease runs out before `b` leads, and what it left is taken as it is.
    let died = time.now();
    while b.leader.step() == Step::Standby {
        assert!(time.now() < died + LEASE * 2, "nobody takes over");
        time.pass(Duration::from_secs(1));
    }
    assert!(b.leader.leads() && !a.leader.leads());
    let before = server.object(Resource::Deployment, "bws-sales");
    b.ctl.reconcile_all(time.now(), 0).unwrap();
    assert!(b.ctl.workspace("sales").unwrap().awake);
    let spec = |d: Option<Value>| d.unwrap()["spec"].clone();
    assert_eq!(
        spec(server.object(Resource::Deployment, "bws-sales")),
        spec(before),
        "an awake workspace's pod is not restarted"
    );
    let lease = server.object(Resource::Lease, "ctl").unwrap();
    assert_eq!(lease["spec"]["leaseTransitions"], 1);

    // the requests the leader before may be finishing keep the workspace up for a while more
    let t = time.now();
    b.ctl.reconcile_all(t + Duration::from_secs(61), 0).unwrap();
    assert_eq!(replicas(&server, "sales"), Some(1));
    b.ctl
        .reconcile_all(t + HANDOVER + Duration::from_secs(60), 0)
        .unwrap();
    assert_eq!(replicas(&server, "sales"), Some(0));
}

#[test]
fn dates_in_the_lease_decide_nothing() {
    for date in ["1999-01-01T00:00:00.000000Z", "2999-01-01T00:00:00.000000Z"] {
        let (server, time, a, b) = two();
        assert_eq!(a.leader.step(), Step::Leading);
        let mut lease = server.object(Resource::Lease, "ctl").unwrap();
        lease["spec"]["renewTime"] = json!(date);
        server.update(Resource::Lease, "ctl", &lease).unwrap();
        assert_eq!(b.leader.step(), Step::Standby);
        time.pass(LEASE - Duration::from_secs(1));
        assert_eq!(b.leader.step(), Step::Standby, "{date}");
        time.pass(Duration::from_secs(1));
        assert_eq!(b.leader.step(), Step::Leading, "{date}");
    }
}

#[test]
fn a_leader_cut_off_stops_writing_and_ends_once_replaced() {
    let (server, time, a, b) = two();
    workspace(&server, "sales");
    a.leader.step();
    a.ctl.reconcile_all(time.now(), 0).unwrap();
    // cut off for longer than the lease while nobody else is there: it changes nothing, its gateway
    // still serves, and it goes on with what it knew
    a.up.store(false, Ordering::SeqCst);
    time.pass(LEASE - CALL);
    assert!(matches!(a.leader.step(), Step::Cut(_)));
    a.up.store(true, Ordering::SeqCst);
    server.take_calls();
    assert!(a.leader.leads());
    assert!(
        a.ctl.set_awake("sales", true).is_err(),
        "too little of the lease left"
    );
    assert!(server.take_calls().is_empty());
    time.pass(CALL);
    assert!(!a.leader.leads() && !a.ctl.is_ready() && a.ctl.serves());
    assert_eq!(a.leader.step(), Step::Leading);
    a.ctl.reconcile_all(time.now(), 0).unwrap();
    assert_eq!(
        replicas(&server, "sales"),
        Some(1),
        "the wake-up it could not write"
    );

    // cut off again, and replaced
    b.leader.step();
    a.up.store(false, Ordering::SeqCst);
    time.pass(LEASE);
    assert_eq!(b.leader.step(), Step::Leading);
    assert!(matches!(a.leader.step(), Step::Cut(_)));
    a.up.store(true, Ordering::SeqCst);
    assert_eq!(a.leader.step(), Step::Deposed);
    // even if the other one is gone since: what it knows is worth nothing
    assert!(b.leader.release());
    assert_eq!(a.leader.step(), Step::Deposed);
    assert!(!a.leader.leads());
}

#[test]
fn a_leader_that_stops_gives_the_lease_back() {
    let (_, _, a, b) = two();
    a.leader.step();
    b.leader.step();
    assert!(!b.leader.release(), "a standby has nothing to give back");
    let c = b; // released: over
    assert_eq!(c.leader.step(), Step::Standby);
    assert!(a.leader.release());
    assert!(!a.leader.leads());
    assert_ne!(a.leader.step(), Step::Leading);
}

#[test]
fn a_released_lease_is_free_at_once_and_a_deleted_one_is_not() {
    let (server, time, a, b) = two();
    a.leader.step();
    b.leader.step();
    a.leader.release();
    assert_eq!(b.leader.step(), Step::Leading);
    // deleted by hand: a standby that knew it waits, the leader makes it again
    let c = replica(&server, &time, "c");
    assert_eq!(c.leader.step(), Step::Standby);
    server.delete(Resource::Lease, "ctl").unwrap();
    assert_eq!(c.leader.step(), Step::Standby);
    assert_eq!(b.leader.step(), Step::Leading);
    assert_eq!(c.leader.step(), Step::Standby);
}

#[test]
fn a_release_waits_for_the_running_write() {
    let (server, _, a, b) = two();
    a.leader.step();
    b.leader.step();
    let (started, go) = (std::sync::Barrier::new(2), std::sync::Barrier::new(2));
    let done = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            a.leader
                .write(|| {
                    started.wait();
                    go.wait();
                    std::thread::sleep(Duration::from_millis(100));
                    done.store(true, Ordering::SeqCst);
                    Ok(())
                })
                .unwrap();
        });
        started.wait();
        s.spawn(|| go.wait());
        assert!(a.leader.release());
        assert!(done.load(Ordering::SeqCst), "given back while a write ran");
    });
    assert!(a.leader.write(|| Ok(())).is_err());
    let lease = server.object(Resource::Lease, "ctl").unwrap();
    assert!(lease["spec"].get("holderIdentity").is_none());
}

/// Three replicas on links that are slow, lose requests and lose answers, restarted at random:
/// whenever a write takes effect, a lease renewal included, no two lead, and nobody but the leader's
/// own calls change an object.
#[test]
fn no_two_lead_whatever_the_network_does() {
    use std::sync::atomic::AtomicU64;
    let server = Arc::new(FakeKube::new());
    let time = Time::new();
    let seed = Arc::new(AtomicU64::new(0x9E37_79B9_7F4A_7C15));
    let roll = {
        let seed = Arc::clone(&seed);
        move |n: u64| {
            let mut x = seed.load(Ordering::SeqCst);
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            seed.store(x, Ordering::SeqCst);
            (x >> 20) % n
        }
    };
    type All = Arc<Mutex<Vec<Arc<Leader>>>>;
    let all: All = Arc::default();
    // one level deep: a replica's step inside another's call
    let inside = Arc::new(AtomicBool::new(false));
    let make = |i: usize, n: usize| {
        let (r, everyone) = (roll.clone(), Arc::clone(&all));
        let (r2, others, inside) = (roll.clone(), Arc::clone(&all), Arc::clone(&inside));
        let link: Arc<dyn Kube> = Arc::new(Link {
            server: Arc::clone(&server),
            time: time.clone(),
            trip: Box::new(move || {
                let slow = if r(4) == 0 { 2500 } else { 300 };
                let ms = |n| Duration::from_millis(n);
                (ms(r(slow)), ms(r(slow)), r(12) != 0, r(12) != 0)
            }),
            meanwhile: Box::new(move || {
                let j = r2(9) as usize;
                if j < 3 && j != i && !inside.swap(true, Ordering::SeqCst) {
                    let other = others.lock().unwrap().get(j).cloned();
                    if let Some(l) = other {
                        l.step();
                    }
                    inside.store(false, Ordering::SeqCst);
                }
            }),
            effect: Box::new(move |res| {
                let g = everyone.lock().unwrap();
                let leading: Vec<usize> = (0..g.len()).filter(|k| g[*k].leads()).collect();
                assert!(leading.len() <= 1, "{leading:?} lead");
                if res != Resource::Lease {
                    assert!(leading.iter().all(|k| *k == i), "{i} writes, {leading:?} leads");
                }
            }),
        });
        let l = Leader::new(Arc::clone(&link), "bi", "ctl", &format!("{i}-{n}"), time.clock());
        (
            l.clone(),
            Leased {
                kube: link,
                leader: l,
            },
        )
    };
    let mut nodes: Vec<_> = (0..3).map(|i| make(i, 0)).collect();
    *all.lock().unwrap() = nodes.iter().map(|n| n.0.clone()).collect();
    let (mut led, mut wrote) = (std::collections::BTreeSet::new(), 0);
    for n in 1..20_000 {
        let i = roll(3) as usize;
        let step = nodes[i].0.step();
        if step == Step::Leading {
            led.insert(nodes[i].0.identity().to_string());
        }
        assert!(all.lock().unwrap().iter().filter(|l| l.leads()).count() <= 1);
        let o = json!({"metadata": {"name": "x"}});
        if nodes[i].1.apply(Resource::Service, "x", &o).is_ok() {
            wrote += 1;
        }
        if step == Step::Deposed || roll(150) == 0 {
            if roll(2) == 0 {
                nodes[i].0.release();
            }
            let new = make(i, n);
            all.lock().unwrap()[i] = new.0.clone();
            nodes[i] = new;
        }
        time.pass(Duration::from_millis(roll(if roll(40) == 0 {
            20_000
        } else {
            700
        })));
    }
    assert!(
        led.len() > 20 && wrote > 1000,
        "{} led, {wrote} writes",
        led.len()
    );
}
