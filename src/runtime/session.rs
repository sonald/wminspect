//! One session: numbers the events, adds what other parts know about them, runs the
//! engine, and passes its questions on. Everything that crosses the engine's border goes
//! through here.

use std::sync::Arc;

use super::legacy::{LegacyKinds, LegacyRules};
use super::mention::Mentions;
use super::record::Recorder;
use super::*;
use crate::desktop::{AppLinker, DesktopIndex};
use crate::dsl::v2::check::Compiled;
use crate::dsl::{RuleSet, SheetDecodeError};
use crate::providers::DecisionProvider;

/// What the threads around the session report.
pub enum News {
    Events(Vec<WindowEvent>),
    /// The desktop entries have changed.
    Index(Arc<DesktopIndex>),
    Input(Input),
}

pub struct Session {
    pub engine: Engine,
    linker: AppLinker,
    legacy: Option<LegacyRules>,
    mentions: Mentions,
    provider: Option<Box<dyn DecisionProvider>>,
    recorder: Option<Recorder>,
    last_event: EventId,
    last_at: Micros,
}

/// The rules of both versions as the engine takes them.
pub fn compile(rules: &RuleSet) -> Result<Compiled, SheetDecodeError> {
    let (_, mut program) = rules.compile()?;
    LegacyKinds::of(&rules.legacy).add_to(&mut program);
    Ok(program)
}

impl Session {
    pub fn new(
        rules: RuleSet,
        config: Config,
        linker: AppLinker,
        provider: Option<Box<dyn DecisionProvider>>,
    ) -> Result<Self, SheetDecodeError> {
        let program = compile(&rules)?;
        let legacy = !LegacyKinds::of(&rules.legacy).is_empty();
        Ok(Self {
            engine: Engine::new(Arc::new(program), config),
            linker,
            legacy: legacy.then(|| LegacyRules::new(rules.legacy)),
            mentions: Mentions::default(),
            provider,
            recorder: None,
            last_event: 0,
            last_at: 0,
        })
    }

    /// Keep everything from here on in a file.
    pub fn record(&mut self, recorder: Recorder) {
        self.recorder = Some(recorder);
    }

    /// Nothing more will happen.
    pub fn end(&mut self) {
        if let Some(mut recorder) = self.recorder.take() {
            recorder.end(&self.engine);
        }
    }

    pub fn step(&mut self, now: Micros, news: Vec<News>) -> Vec<Effect> {
        let mut inputs = Vec::new();
        for item in news {
            match item {
                News::Input(input) => {
                    let events = match &input {
                        Input::Context(context) => self.mentions.set_context(context, now),
                        _ => Vec::new(),
                    };
                    inputs.push(input);
                    for event in events {
                        inputs.push(Input::Event(self.annotate(event)));
                    }
                }
                News::Events(events) => {
                    for event in events {
                        inputs.push(Input::Event(self.annotate(event)));
                    }
                }
                News::Index(index) => {
                    for event in self.linker.set_index(index, now) {
                        inputs.push(Input::Event(self.annotate(event)));
                    }
                }
            }
        }
        let mut effects = Vec::new();
        loop {
            if let Some(recorder) = &mut self.recorder {
                recorder.before(now, &inputs);
            }
            let more = self.engine.step(now, inputs);
            if let Some(recorder) = &mut self.recorder {
                recorder.after(&self.engine, &more);
            }
            inputs = self.dispatch(&more);
            effects.extend(more);
            if inputs.is_empty() {
                return effects;
            }
        }
    }

    fn annotate(&mut self, mut event: WindowEvent) -> WindowEvent {
        // Events come from more than one thread. Their order here is the one that counts,
        // and time does not run backwards in it.
        self.last_event += 1;
        self.last_at = self.last_at.max(event.at);
        event.id = self.last_event;
        event.at = self.last_at;
        if !matches!(
            event.kind,
            EventKind::AppsChanged | EventKind::ContextChanged
        ) {
            self.linker.annotate(&mut event);
            self.mentions.annotate(&mut event);
        }
        if let Some(legacy) = &mut self.legacy {
            legacy.annotate(&mut event);
        }
        event
    }

    /// Hand questions to the provider. Returns what it turned away.
    fn dispatch(&mut self, effects: &[Effect]) -> Vec<Input> {
        let Some(provider) = &self.provider else {
            return Vec::new();
        };
        let mut batch = Vec::new();
        for effect in effects {
            match effect {
                Effect::Ask(request) => batch.push(request.clone()),
                Effect::Cancel(requests) => provider.cancel(requests),
                _ => {}
            }
        }
        if batch.is_empty() {
            return Vec::new();
        }
        let rejected = match provider.submit(batch) {
            Ok(()) => Vec::new(),
            Err(error) => error.rejected,
        };
        rejected
            .into_iter()
            .map(|request| {
                Input::Receipt(Completion {
                    request,
                    outcome: Outcome::Failed(ProviderError::Overloaded),
                })
            })
            .collect()
    }
}
