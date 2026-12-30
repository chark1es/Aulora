//! Google Slides: reading a presentation, and an edit from its plan to the look at the
//! result.
//!
//! Google takes a change only to the very revision that it names. So nothing of anybody
//! else's is ever overwritten, and a request whose answer was lost can't get in any more as
//! soon as there is another revision.
use super::{
    KEPT, KEPT_MS, MARK, READ_MS, Trip, VIEW_MS, WRITE_MS, call,
    deck::{self, Deck, Shape, Slide},
    doc::{Par, same_looks},
    expired,
    journal::Known,
    on_its_way,
    plan::STEPS,
    refused,
    shapes::Plan,
    throttle, unknown, unreached,
};
use crate::{
    Caller, Error, Result, State,
    files::{
        edit::Refusal,
        engines::{align, certain, nearly, says, split},
        native::Entry,
    },
};
use aulora_api::{
    Id,
    documents::{self as wire, Content, Edits, SlideEdit},
    files::{EditedGoogle, GoogleChange, GoogleContent, Place, ReadGoogle, Review},
};
use aulora_drive_sync::DriveError;
use aulora_google_drive::undone;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{ops::Range, sync::Arc};

/// How often an edit is fitted into what others have just written.
const TRIES: usize = 3;
/// After this long a request that nobody heard of again isn't expected to arrive any more.
const LATE_MS: i64 = 2 * WRITE_MS;
/// What Google's rounding can do to a place, in EMU: a tenth of a point.
const NEAR: i64 = 1270;

const SLIDE: &str = "somebody changed or removed that slide";
const SHAPE: &str = "somebody removed that shape";
const PARAGRAPH: &str = "somebody changed or removed that paragraph";
const LOOK: &str = "somebody changed the look of that too";

/// One reading that is kept in memory.
pub(in crate::files) struct Kept {
    google: Id,
    revision: String,
    at: i64,
    deck: Arc<Deck>,
}

fn remembered(state: &State, google: &Id, revision: &str, age: i64) -> Option<Arc<Deck>> {
    let mut kept = crate::files::hold(&state.files().decks);
    let now = state.now();
    kept.retain(|one| one.at > now - KEPT_MS);
    let mut found = kept.iter().rev();
    let found =
        found.find(|one| one.google == *google && one.revision == revision && one.at > now - age);
    found.map(|one| one.deck.clone())
}

fn remember(state: &State, google: &Id, revision: String, deck: Arc<Deck>) {
    let mut kept = crate::files::hold(&state.files().decks);
    kept.retain(|one| one.google != *google || one.revision != revision);
    kept.push_back(Kept {
        google: google.clone(),
        revision,
        at: state.now(),
        deck,
    });
    while kept.len() > 1 && kept.iter().map(|one| one.deck.weight()).sum::<usize>() > KEPT {
        kept.pop_front();
    }
}

/// The presentation as it is now, and the name of its revision.
async fn fetch(
    state: &State,
    google: &Id,
    connection: &str,
    drive_file: &str,
) -> Result<(String, Arc<Deck>)> {
    let adapter = crate::files::drive::google(state).await?;
    let call = call(connection, READ_MS);
    let bytes = adapter.presentation(&call, drive_file, deck::FIELDS).await;
    let bytes = bytes.map_err(unreached)?;
    let read = tokio::task::spawn_blocking(move || {
        let deck = deck::read(&bytes)?;
        // Whoever may only read gets no revision from Google. This names what they saw.
        let revision = deck.revision.clone().unwrap_or_else(|| {
            let digest = Sha256::digest(&bytes);
            let digest: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
            format!("read-{digest}")
        });
        Ok::<_, Refusal>((revision, Arc::new(deck)))
    });
    let (revision, deck) = read.await.map_err(anyhow::Error::from)?.map_err(refused)?;
    remember(state, google, revision.clone(), deck.clone());
    Ok((revision, deck))
}

pub(super) async fn read(
    state: &State,
    caller: &Caller,
    entry: &Entry,
    asked: &ReadGoogle,
) -> Result<GoogleContent> {
    let connection = entry.connection()?;
    let known = asked.revision.as_deref();
    let known = known.and_then(|revision| {
        let deck = remembered(state, &entry.id, revision, VIEW_MS)?;
        Some((revision.to_owned(), deck))
    });
    let (revision, deck) = match known {
        Some(known) => known,
        None => {
            throttle(state, caller, "read").await?;
            fetch(state, &entry.id, connection, &entry.drive_file).await?
        }
    };
    let own = deck.clone();
    let parts = tokio::task::spawn_blocking(move || split(own.shown())).await;
    let mut parts = parts.map_err(anyhow::Error::from)?.map_err(refused)?;
    if asked.part >= parts.len() {
        return Err(Error::invalid("There is no such part."));
    }
    Ok(GoogleContent {
        revision,
        can_edit: deck.revision.is_some(),
        tabs: Vec::new(),
        tab: String::new(),
        parts: parts.len(),
        content: Content::Deck(wire::Deck {
            width: deck.width,
            height: deck.height,
            layouts: match asked.part {
                0 => deck.layouts(),
                _ => Vec::new(),
            },
            slides: parts.swap_remove(asked.part),
        }),
    })
}

fn steps(change: &GoogleChange) -> Result<&[SlideEdit], Refusal> {
    let GoogleChange::Edit {
        edits: Edits::Deck(steps),
        ..
    } = change
    else {
        return Err(Refusal::No("those aren't changes of a presentation".into()));
    };
    match steps.len() {
        0 => Err(Refusal::No("nothing was asked for".into())),
        1..=STEPS => Ok(steps),
        _ => Err(Refusal::No("those are too many changes at once".into())),
    }
}

// --- In a newer presentation ---

fn moved<T>(why: &'static str) -> Result<T, Refusal> {
    Err(Refusal::Moved(why.into()))
}

/// Slides and shapes keep their names, so they are found again wherever they are.
struct Decks<'a> {
    own: &'a Deck,
    theirs: &'a Deck,
}

impl Decks<'_> {
    fn slide(&self, at: usize) -> Result<usize, Refusal> {
        let own = self.own.slides.get(at);
        let own = own.ok_or(Refusal::No("there is no such slide".into()))?;
        let there = self.theirs.slides.iter().position(|it| it.id == own.id);
        there.ok_or(Refusal::Moved(SLIDE.into()))
    }

    /// Where something goes that was to stand in front of slide `at`, or after the last.
    fn before(&self, at: usize) -> Result<usize, Refusal> {
        if at >= self.own.slides.len() {
            return Ok(self.theirs.slides.len());
        }
        self.slide(at)
    }

    fn shape(&self, slide: usize, shape: u32) -> Result<u32, Refusal> {
        let own = &self.own.slides[slide];
        let at = own.shape(shape);
        let at = at.ok_or(Refusal::No("that shape isn't on the slide".into()))?;
        let there = &self.theirs.slides[self.slide(slide)?];
        let there = there.number(&own.shapes[at].id);
        there.ok_or(Refusal::Moved(SHAPE.into()))
    }

    fn text(
        &self,
        slide: &mut usize,
        text: &mut usize,
        paragraph: &mut usize,
        joins: bool,
    ) -> Result<(), Refusal> {
        let there = self.slide(*slide)?;
        let (own, theirs) = (&self.own.slides[*slide], &self.theirs.slides[there]);
        let at = own.text(*text);
        let at = at.ok_or(Refusal::No("there is no such text".into()))?;
        let own = &own.shapes[at];
        let same = theirs.shapes.iter().position(|it| it.id == own.id);
        let same = same.and_then(|at| Some((at, theirs.text_of(at)?)));
        let (at, place) = same.ok_or(Refusal::Moved(SHAPE.into()))?;
        let map = certain(&own.texts(), &theirs.shapes[at].texts(), |text| says(text));
        let find = |at: usize| match map.get(at) {
            Some(Some(found)) => Ok(*found),
            _ => moved(PARAGRAPH),
        };
        let found = find(*paragraph)?;
        if joins && find(*paragraph + 1)? != found + 1 {
            return moved(PARAGRAPH);
        }
        (*slide, *text, *paragraph) = (there, place, found);
        Ok(())
    }

    /// Whether two paragraphs, by slide, text and place, agree in what a change would put
    /// something else in place of.
    fn agree<T: PartialEq>(
        &self,
        own: (usize, usize, usize),
        theirs: (usize, usize, usize),
        look: impl Fn(&Deck, &Par) -> T,
    ) -> Result<(), Refusal> {
        let read = |deck: &Deck, (slide, text, paragraph): (usize, usize, usize)| {
            let slide = deck.slides.get(slide)?;
            let text = slide.shapes[slide.text(text)?].text.as_ref()?;
            Some(look(deck, text.get(paragraph)?))
        };
        match read(self.own, own) == read(self.theirs, theirs) {
            true => Ok(()),
            false => moved(LOOK),
        }
    }

    /// The same for these letters and how each of them looks.
    fn agree_in(
        &self,
        own: (usize, usize, usize),
        theirs: (usize, usize, usize),
        range: Range<usize>,
    ) -> Result<(), Refusal> {
        self.agree(own, theirs, |deck, par| {
            let units = par.units.get(range.clone()).unwrap_or_default().iter();
            let looks = units.map(|unit| deck.looks.get(unit.look as usize).cloned());
            looks.collect::<Vec<_>>()
        })
    }

    fn fit(&self, edit: &mut SlideEdit) -> Result<(), Refusal> {
        let count = self.theirs.slides.len();
        match edit {
            // A slide that somebody else has moved would go back.
            SlideEdit::MoveSlide { .. } => {
                let ids = |deck: &Deck| -> Vec<String> {
                    deck.slides.iter().map(|slide| slide.id.clone()).collect()
                };
                if ids(self.own) != ids(self.theirs) {
                    return moved("somebody added, moved or removed slides");
                }
            }
            SlideEdit::AddSlide { seen, at, layout } => {
                let own = self.own.layouts.get(*layout);
                let own = own.ok_or(Refusal::No("there is no such layout".into()))?;
                let there = self.theirs.layouts.iter().position(|it| it.id == own.id);
                let Some(there) = there else {
                    return moved("somebody removed that layout");
                };
                (*seen, *at, *layout) = (count, self.before(*at)?, there);
            }
            SlideEdit::DuplicateSlide { seen, slide } => {
                (*seen, *slide) = (count, self.slide(*slide)?);
            }
            // Only as it was seen, or somebody's change would go with it.
            SlideEdit::RemoveSlide { seen, slide } => {
                let there = self.slide(*slide)?;
                if self.own.slides[*slide].whole != self.theirs.slides[there].whole {
                    return moved("somebody changed what would be removed");
                }
                (*seen, *slide) = (count, there);
            }
            // It says where the shape was.
            SlideEdit::PlaceShape { slide, shape, .. } => {
                let there = self.slide(*slide)?;
                (*shape, *slide) = (self.shape(*slide, *shape)?, there);
            }
            SlideEdit::StyleShape {
                slide,
                shape,
                fill,
                line,
            } => {
                let (at, there) = (self.slide(*slide)?, self.shape(*slide, *shape)?);
                let find = |deck: &Deck, slide: usize, shape: u32| {
                    let slide = &deck.slides[slide];
                    let shape = &slide.shapes[slide.shape(shape)?];
                    let line = line.as_ref();
                    let paint = line.filter(|line| line.paint.is_some());
                    let width = line.filter(|line| line.width.is_some());
                    Some((
                        fill.as_ref().map(|_| shape.fill.clone()),
                        paint.map(|_| shape.line.paint.clone()),
                        width.map(|_| shape.line.width),
                    ))
                };
                if find(self.own, *slide, *shape) != find(self.theirs, at, there) {
                    return moved(LOOK);
                }
                (*shape, *slide) = (there, at);
            }
            SlideEdit::JoinParagraphs {
                slide,
                text,
                paragraph,
                ..
            } => {
                let was = (*slide, *text, *paragraph + 1);
                self.text(slide, text, paragraph, true)?;
                let now = (*slide, *text, *paragraph + 1);
                // The look of the second goes, and its text stays.
                self.agree(was, now, |_, par| (par.align, par.list, par.right_to_left))?;
            }
            // Letters that are typed over go, with their look. If there are none, nothing goes.
            SlideEdit::FormatText {
                slide,
                text,
                paragraph,
                start,
                end,
                ..
            }
            | SlideEdit::Type {
                slide,
                text,
                paragraph,
                start,
                end,
                ..
            } => {
                let was = (*slide, *text, *paragraph);
                self.text(slide, text, paragraph, false)?;
                self.agree_in(was, (*slide, *text, *paragraph), *start..*end)?;
            }
            SlideEdit::FormatParagraph {
                slide,
                text,
                paragraph,
                align,
                level,
                list,
                no_list,
                ..
            } => {
                let was = (*slide, *text, *paragraph);
                self.text(slide, text, paragraph, false)?;
                let lists = level.is_some() || list.is_some() || *no_list;
                let align = align.is_some();
                self.agree(was, (*slide, *text, *paragraph), |_, par| {
                    (align.then_some(par.align), lists.then_some(par.list))
                })?;
            }
            SlideEdit::SplitParagraph {
                slide,
                text,
                paragraph,
                ..
            } => self.text(slide, text, paragraph, false)?,
        }
        Ok(())
    }
}

/// All steps for the presentation as it is now. Each is made to both, because the next one
/// counts from there. What was right in the old one and isn't in the new one has moved.
fn refit(
    own: &Deck,
    theirs: &Deck,
    steps: &[SlideEdit],
    mark: &str,
) -> Result<Vec<SlideEdit>, Refusal> {
    let (mut own, mut theirs) = (own.clone(), theirs.clone());
    let mut made = Vec::with_capacity(steps.len());
    for step in steps {
        let mut there = step.clone();
        let decks = Decks {
            own: &own,
            theirs: &theirs,
        };
        let fits = decks.fit(&mut there);
        // Wrong already where it was seen: that is for the plan to say.
        Plan::new(&mut own, mark).step(step)?;
        fits?;
        let done = Plan::new(&mut theirs, mark).step(&there);
        done.map_err(|why| match why {
            Refusal::No(why) => Refusal::Moved(why),
            why => why,
        })?;
        made.push(there);
    }
    Ok(made)
}

/// An edit as Google gets it, and what it should come to.
struct Prepared {
    requests: Vec<Value>,
    expected: Deck,
}

fn prepare(
    seen: &Deck,
    now: &Deck,
    same: bool,
    steps: &[SlideEdit],
    mark: &str,
) -> Result<Prepared, Refusal> {
    let fitted;
    let steps = if same {
        steps
    } else {
        fitted = refit(seen, now, steps, mark)?;
        fitted.as_slice()
    };
    let mut expected = now.clone();
    let mut plan = Plan::new(&mut expected, mark);
    for step in steps {
        plan.step(step)?;
    }
    let requests = plan.requests;
    Ok(Prepared { requests, expected })
}

// --- The look afterwards ---

fn find<'a>(deck: &'a Deck, slide: &str, shape: &str) -> Option<(usize, usize, &'a Shape)> {
    let at = deck.slides.iter().position(|it| it.id == slide)?;
    let shapes = &deck.slides[at].shapes;
    let place = shapes.iter().position(|it| it.id == shape)?;
    Some((at, place, &shapes[place]))
}

fn touched(shape: &Shape) -> bool {
    shape.text.iter().flatten().any(|par| par.touched)
}

fn close(a: &Shape, b: &Shape) -> bool {
    let (Some(a), Some(b)) = (a.geometry, b.geometry) else {
        return a.geometry == b.geometry;
    };
    let near = |a: i64, b: i64| (a - b).abs() <= NEAR;
    let turned = (a.rotation - b.rotation).rem_euclid(21_600_000);
    near(a.x, b.x)
        && near(a.y, b.y)
        && near(a.width, b.width)
        && near(a.height, b.height)
        && turned.min(21_600_000 - turned) <= 600
        && (a.flip_horizontal, a.flip_vertical) == (b.flip_horizontal, b.flip_vertical)
}

/// Lists each paragraph of the edit that reads differently than it should.
fn review(expected: &Deck, now: &Deck) -> Vec<Review> {
    let mut all = Vec::new();
    for slide in expected.slides.iter().filter(|slide| !slide.fresh) {
        for shape in slide.shapes.iter().filter(|shape| touched(shape)) {
            let wanted = shape.texts();
            let there = find(now, &slide.id, &shape.id);
            let found = there.map(|(_, _, shape)| shape.texts()).unwrap_or_default();
            let exact = align(&wanted, &found);
            let near = nearly(&exact, found.len());
            let pars = shape.text.iter().flatten().enumerate();
            for (at, _) in pars.filter(|(at, par)| par.touched && exact[*at].is_none()) {
                let place = there.and_then(|(slide, shape, _)| {
                    let text = now.slides[slide].text_of(shape)?;
                    let paragraph = near[at]?;
                    Some(Place::Text {
                        slide,
                        text,
                        paragraph,
                    })
                });
                all.push(Review {
                    yours: wanted[at].clone(),
                    now: near[at].map(|at| found[at].clone()),
                    at: place,
                    cell: None,
                });
            }
        }
    }
    all
}

fn order(deck: &Deck) -> Vec<&str> {
    deck.slides.iter().map(|slide| slide.id.as_str()).collect()
}

/// Whether nobody has given anything on a slide another look than it should have after an edit. Both
/// read alike.
fn dressed_alike(expected: (&Deck, &Slide), now: (&Deck, &Slide)) -> bool {
    let mut shapes = expected.1.shapes.iter().zip(&now.1.shapes);
    shapes.all(|(a, b)| {
        let mut pars = a.text.iter().flatten().zip(b.text.iter().flatten());
        (&a.fill, &a.line.paint) == (&b.fill, &b.line.paint)
            && pars.all(|(one, other)| {
                same_looks((one, &expected.0.looks), (other, &now.0.looks))
                    && (one.touched || (one.align, one.list) == (other.align, other.list))
            })
    })
}

/// Whether both read alike, as far as an edit here can change it.
fn alike(expected: &Deck, now: &Deck) -> bool {
    let shapes = |slide: &Slide| -> Vec<(String, Vec<String>)> {
        let each = slide.shapes.iter();
        each.map(|shape| (shape.id.clone(), shape.texts()))
            .collect()
    };
    let slides = expected.slides.iter().zip(&now.slides);
    order(expected) == order(now)
        && slides.into_iter().all(|(a, b)| {
            a.fresh
                || (shapes(a) == shapes(b)
                    && a.shapes.iter().zip(&b.shapes).all(|(a, b)| close(a, b))
                    && dressed_alike((expected, a), (now, b)))
        })
}

/// What became of an edit whose answer was lost, now that there is another revision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Became {
    Landed,
    /// It didn't get in, and can't any more. Made again it does no harm.
    Never,
    Unknown,
}

/// Compares everything that the edit was about with how it was before and should be after.
fn became(base: &Deck, expected: &Deck, now: &Deck) -> Became {
    // Whether it is as it should be, and whether it is as it was.
    let mut signs: Vec<(bool, bool)> = Vec::new();
    let (was, wanted, is) = (order(base), order(expected), order(now));
    for id in wanted.iter().filter(|id| !was.contains(id)) {
        let there = is.contains(id);
        signs.push((there, !there));
    }
    for id in was.iter().filter(|id| !wanted.contains(id)) {
        let there = is.contains(id);
        signs.push((!there, there));
    }
    // The order of those that are in all three.
    let common = |ids: &[&str]| -> Vec<String> {
        let all = ids
            .iter()
            .filter(|id| [&was, &wanted, &is].iter().all(|deck| deck.contains(id)));
        all.map(|id| (*id).to_owned()).collect()
    };
    let (before, after, there) = (common(&was), common(&wanted), common(&is));
    if before != after {
        signs.push((there == after, there == before));
    }
    for slide in expected.slides.iter().filter(|slide| !slide.fresh) {
        for shape in &slide.shapes {
            let (text, moved) = (touched(shape), shape.moved);
            if !text && !moved {
                continue;
            }
            let old = find(base, &slide.id, &shape.id);
            let new = find(now, &slide.id, &shape.id);
            let (Some((_, _, old)), Some((_, _, new))) = (old, new) else {
                return Became::Unknown;
            };
            if text {
                let new = new.texts();
                signs.push((new == shape.texts(), new == old.texts()));
            }
            if moved {
                signs.push((close(new, shape), close(new, old)));
            }
        }
    }
    let landed = signs.iter().all(|(landed, _)| *landed);
    if signs.iter().all(|(_, never)| *never) {
        // Also if only looks were changed, which can be done twice.
        Became::Never
    } else if landed {
        Became::Landed
    } else {
        Became::Unknown
    }
}

impl Trip<'_> {
    /// What the names of new slides start with. Google has room for 50 letters.
    fn names(&self) -> String {
        let own = self.mark.rsplit('-').next().unwrap_or_default();
        format!("{MARK}{own}")
    }

    async fn deck(&self) -> Result<(String, Arc<Deck>)> {
        let (state, google) = (self.edit.state, self.edit.google);
        fetch(state, google, self.connection, self.drive_file).await
    }

    /// It is in the presentation. Reads that back and says what is different. `after` is the
    /// revision that Google said it made, and `others` that it was fitted into what somebody
    /// else had written.
    async fn landed_deck(
        &self,
        after: Option<String>,
        expected: Option<&Deck>,
        others: bool,
    ) -> Result<EditedGoogle> {
        let found = self.deck().await.ok();
        let answer = match (found, expected) {
            (Some((revision, now)), Some(expected)) => {
                let review = review(expected, &now);
                let alone = after.as_ref() == Some(&revision) || alike(expected, &now);
                EditedGoogle::Saved {
                    revision: Some(revision),
                    merged: others || !alone || !review.is_empty(),
                    checked: true,
                    review,
                }
            }
            (found, _) => EditedGoogle::Saved {
                revision: found.map(|(revision, _)| revision).or(after),
                merged: true,
                checked: false,
                review: Vec::new(),
            },
        };
        self.edit.done(answer).await
    }

    async fn plan(
        &self,
        seen: &Arc<Deck>,
        now: &Arc<Deck>,
        steps: &[SlideEdit],
    ) -> Result<Result<Prepared, Refusal>> {
        let same = Arc::ptr_eq(seen, now) || seen.revision == now.revision;
        let (seen, now, steps) = (seen.clone(), now.clone(), steps.to_vec());
        let mark = self.names();
        let made = move || prepare(&seen, &now, same, &steps, &mark);
        Ok(tokio::task::spawn_blocking(made)
            .await
            .map_err(anyhow::Error::from)?)
    }

    /// An earlier try got no answer, and the presentation isn't `base` any more.
    async fn settle_deck(
        &self,
        asked: &str,
        base: &str,
        now: &Deck,
        steps: &[SlideEdit],
    ) -> Result<(Became, Option<Deck>)> {
        // A slide with a name of this edit can only come from it.
        let own = format!("{}-", self.names());
        let marked = now.slides.iter().any(|slide| slide.id.starts_with(&own));
        let (state, google) = (self.edit.state, self.edit.google);
        let known = |revision: &str| remembered(state, google, revision, KEPT_MS);
        if let (Some(seen), Some(base)) = (known(asked), known(base))
            && let Ok(prepared) = self.plan(&seen, &base, steps).await?
        {
            let became = became(&base, &prepared.expected, now);
            return Ok((became, Some(prepared.expected)));
        }
        // The server has forgotten what it was about.
        Ok((
            if marked {
                Became::Landed
            } else {
                Became::Unknown
            },
            None,
        ))
    }

    /// From what the person saw to what came of it.
    pub async fn edit_deck(
        &self,
        fresh: bool,
        revision: Option<&str>,
        change: GoogleChange,
    ) -> Result<EditedGoogle> {
        let state = self.edit.state;
        let (mut before, mut pending) = match self.edit.known().await? {
            Known::Done(answer) => return Ok(answer),
            Known::New if !fresh => return Err(expired()),
            Known::New => (None, None),
            Known::Sent { base, at } => (Some(at), Some(base)),
        };
        let asked = revision.ok_or_else(|| Error::invalid("Say which revision you saw."))?;
        let steps = steps(&change).map_err(refused)?;
        for _ in 0..TRIES {
            let (revision, now) = self.deck().await?;
            if let Some(base) = pending.take_if(|base| *base != revision) {
                let (became, expected) = self.settle_deck(asked, &base, &now, steps).await?;
                match became {
                    Became::Landed => {
                        return self
                            .landed_deck(None, expected.as_ref(), base != asked)
                            .await;
                    }
                    Became::Never => {}
                    // Another server can be about to find out.
                    Became::Unknown if before.is_some_and(|at| state.now() < at + LATE_MS) => {
                        return Err(unknown());
                    }
                    Became::Unknown => {
                        return self.edit.done(EditedGoogle::Unsure { revision }).await;
                    }
                }
            }
            let Some(seen) = remembered(state, self.edit.google, asked, KEPT_MS) else {
                // What they saw is gone, so nobody can say where their places are now.
                return Ok(gone(
                    revision,
                    "the presentation has changed since you opened it",
                ));
            };
            if now.revision.is_none() {
                return Err(Error::denied());
            }
            let prepared = match self.plan(&seen, &now, steps).await? {
                Ok(prepared) => prepared,
                Err(Refusal::Moved(why)) => return Ok(gone(revision, why)),
                Err(why) => return Err(refused(why)),
            };
            let others = revision != asked;
            if prepared.requests.is_empty() {
                // It is like that already.
                let (none, expected) = (Some(revision), &prepared.expected);
                if !self.edit.send(asked, before, state.now()).await? {
                    return Err(on_its_way());
                }
                return self.landed_deck(none, Some(expected), others).await;
            }
            let at = state.now();
            if !self.edit.send(&revision, before, at).await? {
                return Err(on_its_way());
            }
            let body = json!({
                "requests": prepared.requests,
                "writeControl": {"requiredRevisionId": revision},
            });
            let adapter = crate::files::drive::google(state).await?;
            let call = call(self.connection, WRITE_MS);
            let sent = adapter.change_presentation(&call, self.drive_file, &body);
            let e = match sent.await {
                Ok(after) => {
                    return self
                        .landed_deck(after, Some(&prepared.expected), others)
                        .await;
                }
                Err(e) => e,
            };
            // An earlier try over the same revision can still be under way. Then this one
            // isn't the last word.
            let certain = undone(e) && before.is_none();
            if certain {
                self.edit.forget().await?;
            } else {
                (before, pending) = (Some(at), Some(revision.clone()));
            }
            if undone(e) && e != DriveError::Refused(400) {
                return Err(unreached(e));
            }
            // Google says the same to a revision that isn't the latest and to a request that
            // it doesn't like. The presentation tells them apart, and it also tells whether
            // a request without an answer can still get in.
            if self.deck().await?.0 == revision {
                return Err(if undone(e) { unreached(e) } else { unknown() });
            }
        }
        let (revision, _) = self.deck().await?;
        if pending.is_some() {
            return Err(unknown());
        }
        Ok(gone(revision, "others are writing there right now"))
    }
}

fn gone(revision: String, why: impl std::fmt::Display) -> EditedGoogle {
    EditedGoogle::Moved {
        revision: Some(revision),
        why: format!("That doesn't fit any more: {why}."),
    }
}
