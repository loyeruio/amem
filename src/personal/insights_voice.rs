//! Style hints describe how a particular turn was phrased. They carry no
//! quoted text, credentials, identity, inferred mood or additional evidence.
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn cues(text: &str, zh: bool) -> Vec<&'static str> {
    let lower = text.to_ascii_lowercase();
    let mut out = Vec::new();
    for (tokens, cn, en) in [
        (
            &[
                "我改主意",
                "想了想",
                "我想了一下",
                "我刚发现",
                "我之前",
                "我原来",
                "我错了",
                "on second thought",
                "i changed my mind",
            ][..],
            "回头再想",
            "reconsiders",
        ),
        (
            &[
                "我怕",
                "担心",
                "他怎么办",
                "她怎么办",
                "换位",
                "为别人",
                "别人用",
                "会不会",
                "what if",
                "worried",
                "how will they",
            ],
            "顾虑或设想",
            "raises a concern",
        ),
        (
            &[
                "你决定",
                "你看着办",
                "交给你",
                "你把握",
                "放心",
                "我相信",
                "你弄得去",
                "up to you",
                "i trust you",
            ],
            "让对方拿主意",
            "leaves a choice open",
        ),
        (
            &[
                "没想到",
                "居然",
                "哈哈",
                "太好了",
                "哇",
                "终于",
                "好家伙",
                "haha",
                "wow",
                "finally!",
            ],
            "有感叹或笑声",
            "reacts out loud",
        ),
        (
            &[
                "我不知道",
                "说不上来",
                "你懂",
                "你能懂",
                "我不确定",
                "大概懂",
                "not sure",
                "does that make sense",
            ],
            "边想边确认",
            "thinks aloud or checks understanding",
        ),
        (
            &[
                "我的意思",
                "我举个",
                "打个比方",
                "比如说",
                "假设你",
                "what i mean",
                "for example",
                "suppose you",
            ],
            "换个说法解释",
            "rephrases or gives an example",
        ),
        (
            &[
                "不对",
                "不太行",
                "不行啊",
                "还是不",
                "你误会",
                "不是这个意思",
                "not quite",
                "that’s not",
                "that's not",
            ],
            "当面纠正",
            "pushes back",
        ),
        (
            &[
                "为什么",
                "凭什么",
                "怎么证明",
                "你确定",
                "依据呢",
                "查出来吗",
                "how do you know",
                "are you sure",
                "why ",
            ],
            "追问理由",
            "asks for the reasoning",
        ),
        (
            &[
                "就行",
                "不用管",
                "只需要",
                "只要",
                "记得",
                "别动",
                "就好",
                "just need",
                "only need",
                "as long as",
            ],
            "交代取舍",
            "sets a boundary",
        ),
    ] {
        if tokens.iter().any(|token| lower.contains(token)) {
            out.push(if zh { cn } else { en });
            if out.len() == 2 {
                break;
            }
        }
    }
    out
}

// A cue is only a pointer back to the very same turn. Omit an empty
// hint to avoid turning plain instructions into personality evidence.
pub(super) fn annotate(turns: &mut [Value], zh: bool) {
    for t in turns {
        let hints = cues(t["text"].as_str().unwrap_or_default(), zh);
        if !hints.is_empty() {
            t["delivery"] = json!(hints);
        }
    }
}

// Compare how common the cues are, never pass another Agent's words or
// interpretations. Keep the strongest original candidate and at least
// one distinctive alternative, without growing the existing four-turn batch.
pub(super) fn select(groups: &mut [Value], zh: bool) {
    let mut counts = BTreeMap::new();
    for group in groups.iter_mut() {
        let Some(turns) = group["verified_user_turns"].as_array_mut() else {
            continue;
        };
        annotate(turns, zh);
        let features: BTreeSet<_> = turns
            .iter()
            .flat_map(|t| t["delivery"].as_array().into_iter().flatten())
            .filter_map(Value::as_str)
            .collect();
        for feature in features {
            *counts.entry(feature.to_owned()).or_insert(0usize) += 1;
        }
    }
    for group in groups {
        let Some(turns) = group["verified_user_turns"].as_array_mut() else {
            continue;
        };
        let rarity = |turn: &Value| {
            turn["delivery"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|label| counts.get(label.as_str()?))
                .copied()
                .min()
                .unwrap_or(usize::MAX)
        };
        if turns.len() > 4 {
            if let Some((i, _)) = turns
                .iter()
                .enumerate()
                .min_by_key(|(_, turn)| rarity(turn))
            {
                if i >= 4 {
                    turns.swap(3, i);
                }
            }
            turns.truncate(4);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tone_is_local_to_the_turn_no_agent_shares_another_utterance() {
        let mut groups = vec![
            json!({"verified_user_turns":[{"text":"记得把旧版存好"},{"text":"第二段"},{"text":"第三段"},{"text":"第四段"},{"text":"我怕别人用着不顺手，先给他试一下吧。","turn_index":42}]}),
            json!({"verified_user_turns":[{"text":"记得检查一下旧版"},{"text":"你决定就好"}]}),
        ];
        select(&mut groups, true);
        let first = &groups[0]["verified_user_turns"];
        assert_eq!(first.as_array().unwrap().len(), 4);
        assert_eq!(first[0]["text"], "记得把旧版存好");
        assert_eq!(first[3]["turn_index"], 42);
        assert_eq!(first[3]["delivery"][0], "顾虑或设想");
        assert!(first[1].get("delivery").is_none());
        assert!(!groups[1].to_string().contains("顾虑") && !groups[1].to_string().contains("别人"));
        assert!(cues("打开项目文件 README", true).is_empty());
        assert_eq!(
            cues("Actually, on second thought I changed my mind.", false),
            vec!["reconsiders"]
        );
        assert_eq!(
            cues("我不确定。打个比方，换个说法。", true),
            vec!["边想边确认", "换个说法解释"]
        );
    }
}
