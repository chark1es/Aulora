//! Carries out what [`Updates`](crate::Updates) decides, in a thread of its own.
use crate::{Done, Offer, Order, Problem, Way, Web, check, feed, install, needs};
use aulora_api_client::Origin;
use semver::Version;
use std::{
    cell::Cell,
    fs, io,
    path::{Path, PathBuf},
    thread,
};
use tokio::sync::mpsc::{self, UnboundedSender};

/// What came of an order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Of [`Order::Ask`].
    Answered(Result<Option<Offer>, Problem>),
    /// How much of a package is there, in percent. Nothing if nobody knows.
    Moved(Option<u8>),
    /// Of [`Order::Load`].
    Loaded(Result<(), Problem>),
    /// Of [`Order::Install`].
    Installed(Result<Done, Problem>),
    /// Of [`Order::Look`]: this server wants a newer app, at least of this version, or it
    /// takes this one.
    Looked {
        server: Origin,
        minimum: Option<String>,
    },
}

/// What a worker has to know.
pub struct Setup {
    pub version: Version,
    pub way: Way,
    /// [`FEED`](crate::FEED), except in a trial.
    pub feed: String,
    /// [`KEY`](crate::KEY), except in a trial.
    pub key: String,
    /// Private to this person. Whatever is in it goes.
    pub room: PathBuf,
}

impl Setup {
    fn file(&self) -> PathBuf {
        self.room.join(self.way.file_name())
    }

    /// The digest of the package that is here, if it is the one of this offer.
    fn checked(&self, offer: &Offer) -> Result<String, Problem> {
        let file = fs::File::open(self.file())?;
        let (signature, version) = (&offer.package.signature, &offer.version);
        let good = check(
            file,
            signature,
            version,
            &self.way.package(version),
            &self.key,
        );
        if good == Err(Problem::Forged) {
            let _ = fs::remove_file(self.file());
        }
        good
    }

    pub async fn ask(&self, web: &Web) -> Result<Option<Offer>, Problem> {
        let answer = web.feed(&self.feed).await?;
        feed::read(&answer, &self.version, self.way.target(), &needs::here())
    }

    pub async fn load(
        &self,
        web: &Web,
        offer: &Offer,
        moved: impl Fn(Option<u8>),
    ) -> Result<(), Problem> {
        clear(&self.room)?;
        let last = Cell::new(None);
        let url = &offer.package.url;
        let file = self.file();
        let loaded = web.load(url, &file, |done, total| {
            let total = total.filter(|total| *total > 0);
            let percent = total.map(|total| (done.min(total) * 100 / total) as u8);
            // Not for each piece, of which there are thousands.
            if last.replace(Some(percent)) != Some(percent) {
                moved(percent);
            }
        });
        loaded.await?;
        self.checked(offer).map(|_| ())
    }

    /// Checks it once more: it can have been here for days.
    pub fn install(&self, offer: &Offer) -> Result<Done, Problem> {
        let digest = self.checked(offer)?;
        let signature = &offer.package.signature;
        install(&self.way, &self.file(), &digest, signature, &self.room)
    }
}

/// Makes this an empty folder that only this person can open.
pub(crate) fn clear(room: &Path) -> io::Result<()> {
    match fs::remove_dir_all(room) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(room)
}

/// The thread ends with this.
pub struct Worker(UnboundedSender<Order>);

impl Worker {
    /// `web` is made in the thread. `tell` hands an event to the thread of the app.
    pub fn start(
        setup: Setup,
        web: impl FnOnce() -> Option<Web> + Send + 'static,
        tell: impl Fn(Event) + Send + 'static,
    ) -> io::Result<Self> {
        let (orders, mut given) = mpsc::unbounded_channel();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        // Not all of it can go from one thread to another, so it begins in there.
        let work = move || async move {
            let Some(web) = web() else {
                return;
            };
            // What the last update needed. On Windows its installer ran from there.
            let _ = clear(&setup.room);
            while let Some(order) = given.recv().await {
                match order {
                    Order::Ask => tell(Event::Answered(setup.ask(&web).await)),
                    Order::Load(offer) => {
                        let moved = |percent| tell(Event::Moved(percent));
                        tell(Event::Loaded(setup.load(&web, &offer, moved).await));
                    }
                    Order::Install(offer) => tell(Event::Installed(setup.install(&offer))),
                    Order::Look(servers) => {
                        for server in servers {
                            let wanted = web.wanted_by(&server, &setup.version).await;
                            if let Some(minimum) = wanted {
                                tell(Event::Looked { server, minimum });
                            }
                        }
                    }
                }
            }
        };
        thread::Builder::new()
            .name("updates".into())
            .spawn(move || runtime.block_on(work()))?;
        Ok(Self(orders))
    }

    pub fn give(&self, order: Order) {
        // Without the thread there are no updates, and nothing else is lost.
        let _ = self.0.send(order);
    }
}
