//! Máquina de estados do estudo (PRD §7). Pura: recebe eventos e devolve o novo estado e os
//! efeitos que a UI deve executar no `<video>`. Assim todo o fluxo é testável sem webview.

use serde::{Deserialize, Serialize};

use crate::{segments::Segments, types::Lang};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum HelpLevel {
    None,
    En,
    Pt,
}

impl HelpLevel {
    /// Próximo nível no "Não entendi": sem legenda → EN → PT (e fica no PT).
    pub fn raised(self) -> Self {
        match self {
            Self::None => Self::En,
            Self::En | Self::Pt => Self::Pt,
        }
    }

    /// Próximo nível no "Mais ajuda": sem legenda → EN → PT → sem legenda.
    pub fn cycled(self) -> Self {
        match self {
            Self::None => Self::En,
            Self::En => Self::Pt,
            Self::Pt => Self::None,
        }
    }

    pub fn subtitle(self) -> Option<Lang> {
        match self {
            Self::None => None,
            Self::En => Some(Lang::En),
            Self::Pt => Some(Lang::PtBr),
        }
    }
}

/// Progresso no trecho atual.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Study {
    pub segment: usize,
    /// Legenda da reprodução atual.
    pub help: HelpLevel,
    pub replays: u32,
    /// Maior ajuda usada neste trecho (o que vai para o registro da tentativa).
    pub max_help: HelpLevel,
}

impl Study {
    pub fn fresh(segment: usize) -> Self {
        Self {
            segment,
            help: HelpLevel::None,
            replays: 0,
            max_help: HelpLevel::None,
        }
    }

    fn with_help(self, help: HelpLevel) -> Self {
        Self {
            help,
            max_help: self.max_help.max(help),
            ..self
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    /// Reproduzindo o trecho (sem legenda, ou com a legenda do nível de ajuda em replays).
    Playing(Study),
    /// Fim do trecho: vídeo parado aguardando Entendi / Não entendi.
    Awaiting(Study),
    /// Repetindo só uma fala; ao terminar volta a `resume` em `return_ms`, sem avançar o episódio.
    CueReplay {
        resume: Box<State>,
        end_ms: u64,
        return_ms: u64,
    },
    /// Pausa pedida pelo usuário; `resume` é o que continua depois.
    Paused(Box<State>),
    Finished,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    SegmentEnd,
    Understood,
    NotUnderstood,
    /// Seguir sem afirmar que entendeu.
    Continue,
    RepeatSegment,
    /// Repetir o trecho com uma legenda escolhida (as opções do "Não entendi").
    RepeatWith(HelpLevel),
    /// `range` vem de `cue_lookup::replay_range` (fala + margem, já com offset).
    ReplayLastCue {
        now_ms: u64,
        range: (u64, u64),
    },
    CueReplayEnd,
    /// "Mais ajuda": troca a legenda em ciclo, sem voltar o vídeo.
    CycleHelp,
    TogglePause,
    /// Navegação manual (setas, linha do tempo). Ignorada no painel de avaliação.
    Seek {
        to_ms: u64,
    },
    /// Os pontos de pausa mudaram (legenda carregada, offset, edição): reancorar em `now_ms`.
    Resegment {
        now_ms: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attempt {
    pub segment: usize,
    pub help_reached: HelpLevel,
    pub replays: u32,
    /// `false` = "Continuar" sem afirmar compreensão.
    pub understood: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Seek(u64),
    Play,
    Pause,
    ShowSubtitle(Option<Lang>),
    RecordAttempt(Attempt),
}

impl State {
    /// Estado ao abrir um vídeo: parado no começo do primeiro trecho.
    pub fn start() -> Self {
        Self::Paused(Box::new(Self::Playing(Study::fresh(0))))
    }

    pub fn study(&self) -> Option<&Study> {
        match self {
            Self::Playing(s) | Self::Awaiting(s) => Some(s),
            Self::CueReplay { resume, .. } | Self::Paused(resume) => resume.study(),
            Self::Finished => None,
        }
    }

    /// Instante em que o motor de reprodução deve disparar um evento por conta própria.
    pub fn boundary(&self, segments: &Segments) -> Option<(u64, Event)> {
        match self {
            // Logo depois de os trechos mudarem, o estado pode apontar para um trecho que não
            // existe mais (até o `Resegment` chegar): sem fim de trecho até lá.
            Self::Playing(s) if s.segment < segments.len() => {
                Some((segments.end(s.segment), Event::SegmentEnd))
            }
            Self::CueReplay { end_ms, .. } => Some((*end_ms, Event::CueReplayEnd)),
            _ => None,
        }
    }
}

pub fn transition(state: &State, event: Event, segments: &Segments) -> (State, Vec<Effect>) {
    use Effect::{Pause, Play, Seek, ShowSubtitle};
    use State::{Awaiting, CueReplay, Finished, Paused, Playing};

    match (state, event) {
        (Playing(s), Event::SegmentEnd) => (Awaiting(*s), vec![Pause]),
        (Awaiting(s), Event::Understood) => advance(s, true, segments),
        (Awaiting(s), Event::Continue) => advance(s, false, segments),
        (Awaiting(s), Event::NotUnderstood) => replay(s.with_help(s.help.raised()), segments),
        (Awaiting(s), Event::RepeatWith(help)) => replay(s.with_help(help), segments),
        (Awaiting(s) | Playing(s), Event::RepeatSegment) => replay(*s, segments),

        (Playing(_) | Awaiting(_) | Paused(_), Event::ReplayLastCue { now_ms, range }) => (
            CueReplay {
                resume: Box::new(state.clone()),
                end_ms: range.1,
                return_ms: now_ms,
            },
            vec![Seek(range.0), Play],
        ),
        // Pedir de novo durante a repetição troca a fala, mas mantém para onde voltar.
        (
            CueReplay {
                resume, return_ms, ..
            },
            Event::ReplayLastCue { range, .. },
        ) => (
            CueReplay {
                resume: resume.clone(),
                end_ms: range.1,
                return_ms: *return_ms,
            },
            vec![Seek(range.0), Play],
        ),
        (
            CueReplay {
                resume, return_ms, ..
            },
            Event::CueReplayEnd,
        ) => {
            let after = if matches!(**resume, Playing(_)) {
                Play
            } else {
                Pause
            };
            ((**resume).clone(), vec![Seek(*return_ms), after])
        }

        (Playing(s), Event::CycleHelp) => {
            let s = s.with_help(s.help.cycled());
            (Playing(s), vec![ShowSubtitle(s.help.subtitle())])
        }
        (Awaiting(s), Event::CycleHelp) => {
            let s = s.with_help(s.help.cycled());
            (Awaiting(s), vec![ShowSubtitle(s.help.subtitle())])
        }

        (Playing(_) | CueReplay { .. }, Event::TogglePause) => (Paused(Box::new(state.clone())), vec![Pause]),
        (Paused(resume), Event::TogglePause) => ((**resume).clone(), vec![Play]),

        (Playing(s), Event::Seek { to_ms }) => {
            let (s, effects) = reseek(s, to_ms, segments);
            (Playing(s), effects)
        }
        (Paused(inner), Event::Seek { to_ms }) if matches!(**inner, Playing(_)) => {
            let (s, effects) = reseek(inner.study().unwrap(), to_ms, segments);
            (Paused(Box::new(Playing(s))), effects)
        }
        (Finished, Event::Seek { to_ms }) => (
            Paused(Box::new(Playing(Study::fresh(segments.index_at(to_ms))))),
            vec![Seek(to_ms), ShowSubtitle(None)],
        ),

        (_, Event::Resegment { now_ms }) => {
            let segment = segments.index_at(now_ms);
            if state.study().is_some_and(|s| s.segment == segment) {
                (state.clone(), vec![])
            } else {
                (
                    Paused(Box::new(Playing(Study::fresh(segment)))),
                    vec![Pause, ShowSubtitle(None)],
                )
            }
        }

        _ => (state.clone(), vec![]),
    }
}

fn advance(s: &Study, understood: bool, segments: &Segments) -> (State, Vec<Effect>) {
    let attempt = Attempt {
        segment: s.segment,
        help_reached: s.max_help,
        replays: s.replays,
        understood,
    };
    let mut effects = vec![Effect::RecordAttempt(attempt), Effect::ShowSubtitle(None)];
    if s.segment + 1 >= segments.len() {
        return (State::Finished, effects);
    }
    // Sem seek: o vídeo já está na fronteira com o próximo trecho.
    effects.push(Effect::Play);
    (State::Playing(Study::fresh(s.segment + 1)), effects)
}

fn replay(s: Study, segments: &Segments) -> (State, Vec<Effect>) {
    let s = Study {
        replays: s.replays + 1,
        ..s
    };
    (
        State::Playing(s),
        vec![
            Effect::Seek(segments.replay_start(s.segment)),
            Effect::ShowSubtitle(s.help.subtitle()),
            Effect::Play,
        ],
    )
}

fn reseek(s: &Study, to_ms: u64, segments: &Segments) -> (Study, Vec<Effect>) {
    let segment = segments.index_at(to_ms);
    if segment == s.segment {
        (*s, vec![Effect::Seek(to_ms)])
    } else {
        (
            Study::fresh(segment),
            vec![Effect::Seek(to_ms), Effect::ShowSubtitle(None)],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Effect::*;
    use HelpLevel as H;
    use State::*;

    fn segs() -> Segments {
        Segments::new([10_000, 30_000], 60_000)
    }

    /// Trecho em que a maior ajuda usada é a atual.
    fn study(segment: usize, help: HelpLevel, replays: u32) -> Study {
        Study {
            segment,
            help,
            replays,
            max_help: help,
        }
    }

    fn go(state: State, event: Event) -> (State, Vec<Effect>) {
        transition(&state, event, &segs())
    }

    #[test]
    fn comeca_pausado_no_primeiro_trecho_e_toca_ao_pedir() {
        assert_eq!(
            go(State::start(), Event::TogglePause),
            (Playing(Study::fresh(0)), vec![Play])
        );
    }

    #[test]
    fn fim_do_trecho_pausa_e_aguarda_avaliacao() {
        let s = study(1, H::En, 1);
        assert_eq!(go(Playing(s), Event::SegmentEnd), (Awaiting(s), vec![Pause]));
        assert_eq!(Playing(s).boundary(&segs()), Some((30_000, Event::SegmentEnd)));
    }

    #[test]
    fn entendi_avanca_sem_seek_e_esconde_a_legenda() {
        let (state, effects) = go(Awaiting(study(0, H::En, 1)), Event::Understood);
        assert_eq!(state, Playing(Study::fresh(1)));
        let attempt = Attempt {
            segment: 0,
            help_reached: H::En,
            replays: 1,
            understood: true,
        };
        assert_eq!(effects, [RecordAttempt(attempt), ShowSubtitle(None), Play]);
    }

    #[test]
    fn nao_entendi_repete_com_ingles_e_depois_com_portugues() {
        let (state, effects) = go(Awaiting(study(1, H::None, 0)), Event::NotUnderstood);
        assert_eq!(state, Playing(study(1, H::En, 1)));
        assert_eq!(effects, [Seek(10_000), ShowSubtitle(Some(Lang::En)), Play]);

        let (state, effects) = go(Awaiting(study(1, H::En, 1)), Event::NotUnderstood);
        assert_eq!(state, Playing(study(1, H::Pt, 2)));
        assert_eq!(effects, [Seek(10_000), ShowSubtitle(Some(Lang::PtBr)), Play]);

        // Já no português, repetir mantém o português.
        let (state, _) = go(Awaiting(study(1, H::Pt, 2)), Event::NotUnderstood);
        assert_eq!(state, Playing(study(1, H::Pt, 3)));
    }

    #[test]
    fn replay_volta_para_a_primeira_fala_e_nao_para_o_inicio_do_video() {
        // O 1º trecho começa em 0, mas a primeira fala é aos 17,4 s.
        let segs = Segments::new([25_500], 60_000).with_speech_starts([17_375, 28_400], 500);
        let (_, effects) = transition(&Awaiting(Study::fresh(0)), Event::NotUnderstood, &segs);
        assert_eq!(effects[0], Seek(16_875));
    }

    #[test]
    fn repetir_trecho_mantem_o_nivel_de_ajuda() {
        let (state, effects) = go(Awaiting(study(2, H::En, 1)), Event::RepeatSegment);
        assert_eq!(state, Playing(study(2, H::En, 2)));
        assert_eq!(effects, [Seek(30_000), ShowSubtitle(Some(Lang::En)), Play]);
    }

    #[test]
    fn continuar_registra_que_nao_entendeu() {
        let (state, effects) = go(Awaiting(study(0, H::Pt, 2)), Event::Continue);
        assert_eq!(state, Playing(Study::fresh(1)));
        assert!(matches!(
            effects[0],
            RecordAttempt(Attempt {
                understood: false,
                ..
            })
        ));
    }

    #[test]
    fn ultimo_trecho_termina_o_episodio() {
        let (state, effects) = go(Awaiting(study(2, H::None, 0)), Event::Understood);
        assert_eq!(state, Finished);
        assert!(!effects.contains(&Play));
    }

    #[test]
    fn ultima_fala_a_partir_do_painel_volta_ao_painel() {
        let awaiting = Awaiting(study(1, H::Pt, 2));
        let event = Event::ReplayLastCue {
            now_ms: 29_970,
            range: (25_000, 28_000),
        };
        let (state, effects) = go(awaiting.clone(), event);
        assert_eq!(effects, [Seek(25_000), Play]);
        assert_eq!(state.boundary(&segs()), Some((28_000, Event::CueReplayEnd)));
        // A legenda não muda durante a repetição: segue o nível do painel.
        assert!(!effects.iter().any(|e| matches!(e, ShowSubtitle(_))));

        let (state, effects) = transition(&state, Event::CueReplayEnd, &segs());
        assert_eq!(state, awaiting);
        assert_eq!(effects, [Seek(29_970), Pause]);
    }

    #[test]
    fn ultima_fala_durante_a_reproducao_continua_de_onde_estava() {
        let playing = Playing(study(1, H::None, 0));
        let (state, _) = go(
            playing.clone(),
            Event::ReplayLastCue {
                now_ms: 15_000,
                range: (11_000, 13_000),
            },
        );
        let (state, effects) = transition(&state, Event::CueReplayEnd, &segs());
        assert_eq!(state, playing);
        assert_eq!(effects, [Seek(15_000), Play]);
    }

    #[test]
    fn pedir_ultima_fala_de_novo_mantem_o_ponto_de_retorno() {
        let (state, _) = go(
            Playing(Study::fresh(1)),
            Event::ReplayLastCue {
                now_ms: 15_000,
                range: (11_000, 13_000),
            },
        );
        let (state, effects) = transition(
            &state,
            Event::ReplayLastCue {
                now_ms: 12_000,
                range: (9_000, 11_000),
            },
            &segs(),
        );
        assert_eq!(effects, [Seek(9_000), Play]);
        let (_, effects) = transition(&state, Event::CueReplayEnd, &segs());
        assert_eq!(effects[0], Seek(15_000));
    }

    #[test]
    fn mais_ajuda_cicla_sem_legenda_en_pt_e_volta_sem_seek() {
        let (state, effects) = go(Playing(study(0, H::None, 0)), Event::CycleHelp);
        assert_eq!(state, Playing(study(0, H::En, 0)));
        assert_eq!(effects, [ShowSubtitle(Some(Lang::En))]);
        let (state, _) = go(Awaiting(study(0, H::En, 0)), Event::CycleHelp);
        assert_eq!(state, Awaiting(study(0, H::Pt, 0)));
        // Depois do PT volta para sem legenda, mas o registro lembra que o PT foi usado.
        let (state, effects) = go(Playing(study(0, H::Pt, 0)), Event::CycleHelp);
        assert_eq!(effects, [ShowSubtitle(None)]);
        assert_eq!(
            state.study().map(|s| (s.help, s.max_help)),
            Some((H::None, H::Pt))
        );
    }

    #[test]
    fn nao_entendi_permite_escolher_a_legenda_do_replay() {
        for (help, subtitle) in [
            (H::None, None),
            (H::En, Some(Lang::En)),
            (H::Pt, Some(Lang::PtBr)),
        ] {
            let (state, effects) = go(Awaiting(study(1, H::En, 1)), Event::RepeatWith(help));
            assert_eq!(state.study().map(|s| (s.help, s.replays)), Some((help, 2)));
            assert_eq!(effects, [Seek(10_000), ShowSubtitle(subtitle), Play]);
        }
    }

    #[test]
    fn tentativa_registra_a_maior_ajuda_usada_mesmo_se_voltou_para_sem_legenda() {
        // Viu com PT e depois escolheu repetir sem legenda antes de dizer "Entendi".
        let (state, _) = go(Awaiting(study(0, H::Pt, 2)), Event::RepeatWith(H::None));
        let (state, _) = transition(&state, Event::SegmentEnd, &segs());
        let (_, effects) = transition(&state, Event::Understood, &segs());
        assert!(matches!(
            effects[0],
            RecordAttempt(Attempt {
                help_reached: H::Pt,
                replays: 3,
                ..
            })
        ));
    }

    #[test]
    fn pausa_manual_preserva_o_estado() {
        let playing = Playing(study(1, H::En, 1));
        let (paused, effects) = go(playing.clone(), Event::TogglePause);
        assert_eq!(effects, [Pause]);
        assert_eq!(paused.study(), playing.study());
        assert_eq!(
            transition(&paused, Event::TogglePause, &segs()),
            (playing, vec![Play])
        );
        // No painel de avaliação, espaço não faz nada (Enter é que avança).
        let awaiting = Awaiting(Study::fresh(0));
        assert_eq!(go(awaiting.clone(), Event::TogglePause), (awaiting, vec![]));
    }

    #[test]
    fn navegar_para_outro_trecho_zera_a_ajuda() {
        let (state, effects) = go(Playing(study(0, H::Pt, 2)), Event::Seek { to_ms: 12_000 });
        assert_eq!(state, Playing(Study::fresh(1)));
        assert_eq!(effects, [Seek(12_000), ShowSubtitle(None)]);
        // Dentro do mesmo trecho, mantém.
        let (state, effects) = go(Playing(study(0, H::En, 1)), Event::Seek { to_ms: 5_000 });
        assert_eq!(state, Playing(study(0, H::En, 1)));
        assert_eq!(effects, [Seek(5_000)]);
        // Pausado também navega; no painel de avaliação, não.
        let (state, _) = go(State::start(), Event::Seek { to_ms: 40_000 });
        assert_eq!(state, Paused(Box::new(Playing(Study::fresh(2)))));
        let awaiting = Awaiting(Study::fresh(0));
        assert_eq!(
            go(awaiting.clone(), Event::Seek { to_ms: 40_000 }),
            (awaiting, vec![])
        );
    }

    #[test]
    fn reancorar_so_muda_algo_se_o_trecho_mudou() {
        let awaiting = Awaiting(study(1, H::En, 1));
        assert_eq!(
            go(awaiting.clone(), Event::Resegment { now_ms: 29_970 }),
            (awaiting, vec![])
        );
        let (state, effects) = go(Playing(study(2, H::En, 1)), Event::Resegment { now_ms: 5_000 });
        assert_eq!(state, Paused(Box::new(Playing(Study::fresh(0)))));
        assert_eq!(effects, [Pause, ShowSubtitle(None)]);
    }

    #[test]
    fn trecho_que_sumiu_apos_reparticao_nao_tem_fim_nem_derruba() {
        // 3 trechos em `segs()`; o estado ainda aponta para o 6º de uma partição anterior.
        assert_eq!(Playing(study(5, H::None, 0)).boundary(&segs()), None);
        assert!(Playing(study(2, H::None, 0)).boundary(&segs()).is_some());
    }
}
