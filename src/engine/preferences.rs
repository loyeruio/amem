#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PreferenceTopic {
    Writing,
    Review,
    Diagnosis,
    Collaboration,
    DevEnv,
}

impl PreferenceTopic {
    pub(crate) const ALL: [Self; 5] = [
        Self::Writing,
        Self::Review,
        Self::Diagnosis,
        Self::Collaboration,
        Self::DevEnv,
    ];

    pub(crate) fn from_key(value: &str) -> Option<Self> {
        match value {
            "writing" => Some(Self::Writing),
            "review" => Some(Self::Review),
            "diagnosis" => Some(Self::Diagnosis),
            "collaboration" => Some(Self::Collaboration),
            "dev_env" => Some(Self::DevEnv),
            _ => None,
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Writing => "writing",
            Self::Review => "review",
            Self::Diagnosis => "diagnosis",
            Self::Collaboration => "collaboration",
            Self::DevEnv => "dev_env",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Writing => "写作",
            Self::Review => "评审",
            Self::Diagnosis => "排查",
            Self::Collaboration => "协作",
            Self::DevEnv => "开发环境",
        }
    }

    pub(crate) fn cue(self) -> &'static str {
        match self {
            Self::Writing => "个人偏好/写作",
            Self::Review => "个人偏好/评审",
            Self::Diagnosis => "个人偏好/排查",
            Self::Collaboration => "个人偏好/协作",
            Self::DevEnv => "个人偏好/开发环境",
        }
    }

    pub(crate) fn for_request(query: &str) -> Vec<Self> {
        let lower = query.trim().to_ascii_lowercase();
        let includes = |terms: &[&str]| terms.iter().any(|term| lower.contains(term));
        let review = ["评审", "审阅", "审查", "review ", "inspect this"]
            .iter()
            .any(|prefix| lower.starts_with(prefix))
            || includes(&[
                "帮我审阅",
                "帮我评审",
                "请审阅",
                "请评审",
                "请帮我审查",
                "做一次代码评审",
                "顺便评审",
                "顺便审阅",
                "先评审",
                "先审阅",
                "帮我看看这段改动",
                "看看这份变更",
                "我的评审偏好",
                "我的审查习惯",
                "my review preferences",
                "please review",
            ]);
        let diagnosis = ["排查", "诊断", "debug ", "troubleshoot "]
            .iter()
            .any(|prefix| lower.starts_with(prefix))
            || includes(&[
                "帮我排查",
                "帮我找出原因",
                "帮忙排查",
                "帮忙定位",
                "继续排查",
                "接着排查",
                "先排查",
                "查一下为什么",
                "我的排查偏好",
                "我的排障习惯",
                "定位一下为什么",
                "please debug",
            ]);
        let drafting = includes(&[
            "写",
            "拟",
            "起草",
            "整理",
            "润色",
            "生成",
            "给我一份",
            "给我份",
            "给我一个",
            "draft ",
            "write ",
            "rewrite ",
            "compose ",
        ]);
        let everyday_message = message_draft_request(&lower);
        let collaboration = continuity_request(&lower)
            || everyday_message
            || includes(&["交接", "安排下一步", "我的协作偏好", "handover", "handoff"]);
        let document = includes(&[
            "文档",
            "说明",
            "手册",
            "报告",
            "纪要",
            "邮件",
            "周报",
            "方案",
            "简报",
            "文案",
            "通知",
            "readme",
            "document",
            "report",
            "email",
            "memo",
            "announcement",
            "guide",
        ]);
        let writing = (drafting && document)
            || everyday_message
            || includes(&[
                "我的写作偏好",
                "我的文风",
                "my writing preferences",
                "my writing style",
            ]);
        [
            (Self::Review, review),
            (Self::Diagnosis, diagnosis),
            (Self::Writing, writing),
            (Self::Collaboration, collaboration),
        ]
        .into_iter()
        .filter_map(|(topic, relevant)| relevant.then_some(topic))
        .collect()
    }

    pub(crate) fn explicit_setting(text: &str) -> Option<(Self, &str)> {
        let text = text.trim().trim_start_matches('请');
        let setting = text
            .strip_prefix("记住我的")
            .or_else(|| text.strip_prefix("更新我的"))?;
        let (label, value) = setting.split_once(['：', ':'])?;
        let topic = match label.trim() {
            "写作偏好" | "文风偏好" | "文档写作偏好" => Self::Writing,
            "评审偏好" | "代码评审偏好" => Self::Review,
            "排查偏好" | "排障偏好" | "诊断偏好" => Self::Diagnosis,
            "协作偏好" | "交接偏好" => Self::Collaboration,
            "开发环境偏好" | "开发偏好" => Self::DevEnv,
            _ => return None,
        };
        Some((topic, value.trim()))
    }
}

pub(crate) fn profile_topics(query: &str) -> Option<Vec<PreferenceTopic>> {
    use PreferenceTopic::{Collaboration, DevEnv, Diagnosis, Review, Writing};
    let query = query.trim().to_ascii_lowercase();
    let mut topics = Vec::new();
    for (topic, terms) in [
        (
            Writing,
            &[
                "写作偏好",
                "文风偏好",
                "写文档的习惯",
                "文档写作习惯",
                "我平时怎么写",
                "my writing style",
                "my writing preference",
            ][..],
        ),
        (
            Review,
            &["评审偏好", "审查习惯", "评审风格", "my review preference"][..],
        ),
        (Diagnosis, &["排查偏好", "排障习惯", "我的诊断习惯"][..]),
        (
            Collaboration,
            &["协作习惯", "协作偏好", "协作风格", "交接偏好"][..],
        ),
        (
            DevEnv,
            &[
                "开发偏好",
                "开发环境偏好",
                "开发习惯",
                "开发环境习惯",
                "平时怎么开发",
                "平时用什么开发",
                "平时用什么开发环境",
                "my development setup",
            ][..],
        ),
    ] {
        if terms.iter().any(|term| query.contains(term)) {
            topics.push(topic);
        }
    }
    if asks_about_communication(&query) && !topics.contains(&Collaboration) {
        topics.push(Collaboration);
    }
    if [
        "个人画像",
        "我的工作习惯",
        "我的工作方向",
        "我的习惯",
        "我的偏好",
        "我的长期偏好",
        "我平时怎么工作",
        "你对我有什么印象",
        "my work habits",
        "my preferences",
        "my profile",
    ]
    .iter()
    .any(|term| query.contains(term))
    {
        Some(PreferenceTopic::ALL.to_vec())
    } else {
        (!topics.is_empty()).then_some(topics)
    }
}

fn asks_about_communication(query: &str) -> bool {
    let has = |phrases: &[&str]| phrases.iter().any(|phrase| query.contains(phrase));
    let self_reference = has(&["跟我", "和我", "对我", "告诉我", "给我", "with me", "to me"]);
    let communication = has(&[
        "沟通",
        "交流",
        "跟我讲",
        "跟我说",
        "对我说",
        "告诉我",
        "和我说",
        "汇报",
        "反馈",
        "communicate",
        "tell me",
        "talk",
    ]);
    let how = has(&["怎么", "怎样", "如何", "什么方式", "how "]);
    let long_term = has(&[
        "平时",
        "喜欢",
        "习惯",
        "通常",
        "一般",
        "拿不准",
        "不确定时",
        "没把握",
        "usually",
        "prefer",
    ]);
    let this_turn = has(&["这次", "这回", "本次", "本轮", "今天", "this time"]);
    self_reference && communication && how && long_term && !this_turn
}

pub(crate) fn continuity_request(query: &str) -> bool {
    let query = query.to_ascii_lowercase();
    [
        "接着",
        "接手",
        "上回",
        "之前那件",
        "刚才那件",
        "我们做到哪",
        "我们最近",
        "最近在忙",
        "做到哪了",
        "下一步从哪",
        "已有进展",
        "上次的进展",
        "进展和卡点",
        "进展、卡点",
        "最近的进展",
        "现有进展",
        "continue where",
        "pick up where",
        "recent progress",
    ]
    .iter()
    .any(|term| query.contains(term))
        || (["继续", "最近", "现在"]
            .iter()
            .any(|term| query.contains(term))
            && [
                "跟进",
                "看一下",
                "推进",
                "在做什么",
                "进展",
                "排查",
                "卡在哪",
                "处理那",
            ]
            .iter()
            .any(|term| query.contains(term)))
}

pub(crate) fn implicit_workspace_activity(query: &str) -> bool {
    let query = query.trim().to_ascii_lowercase();
    let pronoun_or_time = [
        "这个项目",
        "当前项目",
        "我们这个项目",
        "我们这两天",
        "我们最近",
        "我们做到",
        "这两天",
        "近两天",
        "最近两天",
        "最近几天",
        "近几天",
        "过去两天",
        "目前",
        "现在",
        "this project",
    ]
    .iter()
    .any(|part| query.starts_with(part));
    pronoun_or_time
        && [
            "推进了什么",
            "推进了哪些",
            "有什么进展",
            "有哪些进展",
            "谁在做",
            "在做什么",
            "干了什么",
            "做了什么",
            "各自",
            "做到哪",
            "卡在哪",
            "下一步",
            " progress",
        ]
        .iter()
        .any(|part| query.contains(part))
}

pub(crate) fn message_draft_request(query: &str) -> bool {
    let query = query.to_ascii_lowercase();
    [
        "发条消息",
        "发一条消息",
        "发条微信",
        "回他一句",
        "回她一句",
        "回个消息",
    ]
    .iter()
    .any(|part| query.contains(part))
        || ["拟", "写", "起草", "润色", "draft ", "write ", "compose "]
            .iter()
            .any(|part| query.contains(part))
            && [
                "一条消息",
                "一句回复",
                "一段回复",
                "一条微信",
                "给同事的消息",
                "给朋友的消息",
                "短信",
                "text to ",
                "message to ",
                "a reply to ",
            ]
            .iter()
            .any(|part| query.contains(part))
}

pub(crate) fn is_personal_preference(scope: &str, code: &str, line: &str) -> bool {
    scope == "global"
        && code.starts_with("[GP")
        && code.ends_with("R]")
        && PreferenceTopic::ALL.iter().any(|topic| {
            line.rsplit_once(" | C:")
                .is_some_and(|(_, cue)| cue == topic.cue())
        })
}

pub(crate) struct PreferenceObservation<'a> {
    pub topic: PreferenceTopic,
    pub value: &'a str,
    pub standing: bool,
    pub standalone: bool,
}

pub(crate) fn observe_preference(text: &str) -> Option<PreferenceObservation<'_>> {
    let text = text.trim();
    let (first, rest) = text
        .split_once(['。', '！', '\r', '\n'])
        .unwrap_or((text, ""));
    let first = first.trim();
    if [
        "这次",
        "这份",
        "这一份",
        "本次",
        "本轮",
        "临时",
        "仅限",
        "只在",
        "这个项目",
        "本项目",
        "对这个客户",
        "这封",
        "举例",
        "假设",
        "如果",
        "这段引文",
        "先试试",
        "暂时",
        "仅供这",
        "今天先",
        "单次",
        "当次",
        "现阶段",
        "这回",
        "本周先",
    ]
    .iter()
    .any(|term| first.contains(term))
    {
        return None;
    }
    let (topic, value, standing) = [
        (
            PreferenceTopic::Writing,
            true,
            &[
                "我平时写文档习惯",
                "我写文档通常",
                "我写文档一直",
                "以后写文档默认",
                "以后帮我写文档都",
                "以后文档默认",
            ][..],
        ),
        (
            PreferenceTopic::Review,
            true,
            &[
                "我平时代码评审习惯",
                "我平时评审习惯",
                "我评审代码通常",
                "以后做代码评审默认",
                "以后帮我评审都",
            ][..],
        ),
        (
            PreferenceTopic::Diagnosis,
            true,
            &[
                "我平时排查问题习惯",
                "我排查故障通常",
                "我排查问题通常",
                "以后碰到故障默认",
                "以后排查默认",
            ][..],
        ),
        (
            PreferenceTopic::Collaboration,
            true,
            &[
                "我平时和你协作习惯",
                "我平时交接习惯",
                "我交接工作通常",
                "以后交接默认",
                "以后接手任务默认",
            ][..],
        ),
        (
            PreferenceTopic::DevEnv,
            true,
            &[
                "我平时开发习惯",
                "我的开发环境一直",
                "我在Windows上开发通常",
                "以后开发环境默认",
            ][..],
        ),
        (
            PreferenceTopic::Writing,
            false,
            &[
                "我写文档更喜欢",
                "我写文档比较喜欢",
                "我更喜欢文档",
                "文稿我更喜欢",
                "我写报告更喜欢",
                "给我写说明时我更喜欢",
                "写给我的说明，我更喜欢",
                "我更喜欢看文档时",
            ][..],
        ),
        (
            PreferenceTopic::Review,
            false,
            &[
                "我评审代码更喜欢",
                "我做代码评审更喜欢",
                "我更喜欢评审意见",
                "看改动的时候我更希望",
                "做代码审查时我更希望",
            ][..],
        ),
        (
            PreferenceTopic::Diagnosis,
            false,
            &[
                "我排查故障更喜欢",
                "排查故障时我更希望",
                "我定位问题更喜欢",
                "遇到故障我更希望",
                "排障时我比较喜欢",
                "我查问题更喜欢",
            ][..],
        ),
        (
            PreferenceTopic::Collaboration,
            false,
            &[
                "我交接工作更喜欢",
                "工作交接时我更希望",
                "我更喜欢接手任务时",
                "我们接续工作时我更希望",
                "接着合作时我更希望",
            ][..],
        ),
    ]
    .into_iter()
    .find_map(|(topic, standing, prefixes)| {
        prefixes
            .iter()
            .find_map(|prefix| first.strip_prefix(prefix))
            .map(|value| (topic, value, standing))
    })?;
    let value = value.trim_matches(|c: char| {
        c.is_whitespace() || matches!(c, ':' | '：' | ',' | '，' | '。' | '！' | '!' | '.')
    });
    if !(4..=175).contains(&value.chars().count()) || value.contains(['?', '？', '`']) {
        return None;
    }
    Some(PreferenceObservation {
        topic,
        value,
        standing,
        standalone: rest.trim().is_empty(),
    })
}

pub(crate) fn equivalent_preference(a: &str, b: &str) -> bool {
    a == b || preference_form(a) == preference_form(b)
}

fn preference_form(text: &str) -> String {
    let mut normalized: String = text
        .chars()
        .filter(|c| {
            !c.is_whitespace() && !matches!(c, '，' | ',' | '、' | '。' | '；' | ';' | '：' | ':')
        })
        .collect();
    if let Some((first, second)) = normalized
        .strip_prefix('在')
        .and_then(|phrase| phrase.split_once("之后才"))
    {
        normalized = format!("先{first}再{second}");
    }
    for (canonical, aliases) in [
        (
            "先给",
            &[
                "开篇先说",
                "开头先讲",
                "开头给出",
                "先给出",
                "先说",
                "先讲",
                "先交代",
            ][..],
        ),
        (
            "再列",
            &[
                "接下来列出",
                "然后列出",
                "然后说明",
                "再说明",
                "再交代",
                "再给出",
                "再列出",
                "接着列",
            ][..],
        ),
        (
            "结论",
            &["最终判断", "核心判断", "主要结论", "最终结论"][..],
        ),
        (
            "依据",
            &[
                "支撑证据",
                "支撑依据",
                "支撑理由",
                "判断依据",
                "理由",
                "证据",
            ][..],
        ),
        ("确认", &["找到", "查明", "核实"][..]),
        (
            "最早的报错依据",
            &["第一个出错的依据", "最早的报错线索", "第一条报错依据"][..],
        ),
        ("改配置", &["调整配置", "改设置", "动配置"][..]),
    ] {
        for alias in aliases {
            normalized = normalized.replace(alias, canonical);
        }
    }
    normalized
}

pub(crate) fn asks_for_preferences(text: &str) -> bool {
    matches!(
        text.trim()
            .trim_start_matches('请')
            .trim_end_matches(['。', '？', '?']),
        "查看我的偏好"
            | "查看我的长期偏好"
            | "我的偏好"
            | "我的长期偏好"
            | "你记住了哪些偏好"
            | "你记住了我哪些偏好"
            | "你记住了我的哪些偏好"
            | "你记住了哪些我的偏好"
            | "我有哪些长期偏好"
            | "列出我的偏好"
    )
}

#[cfg(test)]
mod tests {
    use super::{continuity_request, equivalent_preference, observe_preference, PreferenceTopic};

    #[test]
    fn detects_a_work_intent_and_keeps_topic_selection_specific() {
        assert_eq!(
            PreferenceTopic::for_request("帮我拟一份迁移说明"),
            vec![PreferenceTopic::Writing]
        );
        assert_eq!(
            PreferenceTopic::for_request("请评审这次的改动"),
            vec![PreferenceTopic::Review]
        );
        assert_eq!(
            PreferenceTopic::for_request("查一下文档服务为什么报错"),
            Vec::new()
        );
        assert_eq!(
            PreferenceTopic::explicit_setting("请记住我的写作偏好：先给结论"),
            Some((PreferenceTopic::Writing, "先给结论"))
        );
        assert_eq!(
            PreferenceTopic::explicit_setting("这次起草文档要先给结论"),
            None
        );
    }

    #[test]
    fn preserves_order_and_scope_when_normalizing_preference_paraphrases() {
        let diagnosis = "先找到第一个出错的证据，再动配置";
        assert!(equivalent_preference(
            diagnosis,
            "在确认最早的报错线索之后才改设置"
        ));
        assert!(!equivalent_preference(
            diagnosis,
            "先动配置，再找到第一个出错的证据"
        ));
        assert!(!equivalent_preference(
            diagnosis,
            "先找到第一个出错的证据，但不要动配置"
        ));
        assert!(observe_preference("我写文档更喜欢这次先放两张截图。").is_none());
        assert!(observe_preference("我写文档更喜欢先给结论。").is_some());
    }

    #[test]
    fn compound_requests_get_independent_topics_without_generic_context() {
        assert_eq!(
            PreferenceTopic::for_request("先评审，再帮我写一份交接说明。"),
            vec![
                PreferenceTopic::Review,
                PreferenceTopic::Writing,
                PreferenceTopic::Collaboration
            ],
        );
        assert!(!continuity_request("帮我算 37 乘以 19"));
        assert!(continuity_request("我们接着看看那件事"));
        assert_eq!(
            PreferenceTopic::for_request("帮我接着排查回调报错，再给我一份现状说明"),
            vec![
                PreferenceTopic::Diagnosis,
                PreferenceTopic::Writing,
                PreferenceTopic::Collaboration
            ],
        );
    }
}
