const imageTag = /<image(?=\s)(?:\s+[\w:-]+(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s"'=<>]+))?)*\s*\/?>(?:\s*<\/image\s*>)?/giu;
const imageAttribute = /(?:^|\s)([\w:-]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>]+))/gu;

export default function remarkTranscriptAttachments() {
  return function transform(tree) {
    function visit(parent) {
      if (!parent.children) return;
      parent.children = parent.children.flatMap((node) => {
        if (node.type !== "html") {
          visit(node);
          return node;
        }
        if (!/^\s*<image(?=\s)/iu.test(node.value)) return node;
        const children = [];
        let end = 0;
        for (const match of node.value.matchAll(imageTag)) {
          const attributes = new Map([...match[0].matchAll(imageAttribute)]
            .map(([, key, double, single, bare]) => [key.toLowerCase(), double ?? single ?? bare]));
          const path = attributes.get("path")?.trim();
          if (!path) continue;
          const name = path.split(/[\\/]/u).filter(Boolean).at(-1) ?? attributes.get("name") ?? path;
          if (match.index > end) children.push({ type: "text", value: node.value.slice(end, match.index) });
          children.push({
            type: "transcriptAttachment",
            data: { hName: "amem-attachment", hProperties: { title: path }, hChildren: [{ type: "text", value: name }] },
          });
          end = match.index + match[0].length;
        }
        if (!children.length) return node;
        if (end < node.value.length) children.push({ type: "text", value: node.value.slice(end) });
        return ["root", "listItem", "blockquote"].includes(parent.type) ? { type: "paragraph", children } : children;
      });
    }
    visit(tree);
  };
}
