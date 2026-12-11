import codebuddyDesktopIcon from "../assets/codebuddy-desktop.png?inline";
import workbuddyDesktopIcon from "../assets/workbuddy-desktop.png?inline";

import qoderMark from "../assets/harness-qoder.svg?inline";
import qwenCodeMark from "../assets/harness-qwen-code.png?inline";
import coStrictMark from "../assets/harness-costrict.png?inline";
import iFlowMark from "../assets/harness-iflow.png?inline";
import mimoMark from "../assets/harness-mimo.ico?inline";

import qclawMark from "../assets/harness-qclaw.png?inline";
import qwenWorkMark from "../assets/harness-qwen-work.png?inline";
import codexMark from "../assets/harness-codex.svg?inline";
import hermesMark from "../assets/harness-hermes.png?inline";

export const vendorMarks = {
  codex: { box: [0, 0, 24, 24], image: codexMark },
  hermes: { box: [0, 0, 88, 88], image: hermesMark },
  // QClaw and Qwen Work desktop product marks from their official sites.
  qclaw: { box: [0, 0, 32, 32], image: qclawMark },
  qwenWork: { box: [0, 0, 48, 48], image: qwenWorkMark },
  // Product icons from Qoder, Qwen Code docs, CoStrict, iFlow and the Xiaomi MiMo site.
  qoder: { box: [0, 0, 206, 206], image: qoderMark },
  qwenCode: { box: [0, 0, 512, 512], image: qwenCodeMark },
  costrict: { box: [0, 0, 32, 32], image: coStrictMark },
  iflow: { box: [0, 0, 72, 72], image: iFlowMark },
  mimo: { box: [0, 0, 32, 32], image: mimoMark },
  // Monochrome marks from Lobe Icons. See docs/ADAPTERS.md for asset sources.
  kimi: {"box":[0,0,24,24],"paths":["M21.846 0a1.923 1.923 0 110 3.846H20.15a.226.226 0 01-.227-.226V1.923C19.923.861 20.784 0 21.846 0z","M11.065 11.199l7.257-7.2c.137-.136.06-.41-.116-.41H14.3a.164.164 0 00-.117.051l-7.82 7.756c-.122.12-.302.013-.302-.179V3.82c0-.127-.083-.23-.185-.23H3.186c-.103 0-.186.103-.186.23V19.77c0 .128.083.23.186.23h2.69c.103 0 .186-.102.186-.23v-3.25c0-.069.025-.135.069-.178l2.424-2.406a.158.158 0 01.205-.023l6.484 4.772a7.677 7.677 0 003.453 1.283c.108.012.2-.095.2-.23v-3.06c0-.117-.07-.212-.164-.227a5.028 5.028 0 01-2.027-.807l-5.613-4.064c-.117-.078-.132-.279-.028-.381z"],"fillRule":"evenodd"},
  minimax: {"box":[0,0,24,24],"paths":["M16.278 2c1.156 0 2.093.927 2.093 2.07v12.501a.74.74 0 00.744.709.74.74 0 00.743-.709V9.099a2.06 2.06 0 012.071-2.049A2.06 2.06 0 0124 9.1v6.561a.649.649 0 01-.652.645.649.649 0 01-.653-.645V9.1a.762.762 0 00-.766-.758.762.762 0 00-.766.758v7.472a2.037 2.037 0 01-2.048 2.026 2.037 2.037 0 01-2.048-2.026v-12.5a.785.785 0 00-.788-.753.785.785 0 00-.789.752l-.001 15.904A2.037 2.037 0 0113.441 22a2.037 2.037 0 01-2.048-2.026V18.04c0-.356.292-.645.652-.645.36 0 .652.289.652.645v1.934c0 .263.142.506.372.638.23.131.514.131.744 0a.734.734 0 00.372-.638V4.07c0-1.143.937-2.07 2.093-2.07zm-5.674 0c1.156 0 2.093.927 2.093 2.07v11.523a.648.648 0 01-.652.645.648.648 0 01-.652-.645V4.07a.785.785 0 00-.789-.78.785.785 0 00-.789.78v14.013a2.06 2.06 0 01-2.07 2.048 2.06 2.06 0 01-2.071-2.048V9.1a.762.762 0 00-.766-.758.762.762 0 00-.766.758v3.8a2.06 2.06 0 01-2.071 2.049A2.06 2.06 0 010 12.9v-1.378c0-.357.292-.646.652-.646.36 0 .653.29.653.646V12.9c0 .418.343.757.766.757s.766-.339.766-.757V9.099a2.06 2.06 0 012.07-2.048 2.06 2.06 0 012.071 2.048v8.984c0 .419.343.758.767.758.423 0 .766-.339.766-.758V4.07c0-1.143.937-2.07 2.093-2.07z"],"fillRule":"evenodd"},
  kiro: {"box":[0,0,24,24],"paths":["M4.594 6.677C6.67-2.226 18.746-2.211 21.16 6.632c.353 1.297 1.725 7.582-1.673 13.747-1.545 2.797-5.841 5.49-6.99 1.883C8.6 25.477 3.315 24.1 5.789 18.609l-.318.143c-3.57 1.305-3.863-1.208-3.173-2.513.45-.84.727-1.335.937-1.897.353-.975.458-1.568.593-2.498.27-1.837.277-3.607.765-5.167zm8.37.01a.92.92 0 00-.81.428c-.217.323-.33.825-.33 1.462 0 .705.15 1.89 1.14 1.89h.008c.757 0 1.214-.705 1.214-1.89 0-.622-.127-1.125-.367-1.455a1.014 1.014 0 00-.855-.435zm4.08 0a.92.92 0 00-.81.428c-.217.323-.33.825-.33 1.462 0 .705.15 1.89 1.14 1.89h.008c.757 0 1.215-.705 1.215-1.89 0-.622-.128-1.125-.368-1.455a1.014 1.014 0 00-.855-.435z"],"fillRule":"evenodd"},

  // Vector reconstruction of the published desktop app icon, zai-org/ZCode.
  // https://github.com/zai-org/ZCode/blob/main/packages/desktop/build/icons/64x64.png
  zcode: {
    box: [0, 0, 64, 64],
    tile: { fill: "#151819", radius: .22 },
    paths: ["M11 13.5h21.5l-4.7 5.7H11zM35.9 13.5h17.8L27.7 50.4H10.5zM36.2 44.8h16.4v5.6H31.9z"],
  },
  // Windows desktop icon, from the installed WorkBuddy application icon resource.
  workbuddy: { box: [0, 0, 256, 256], image: workbuddyDesktopIcon },
  // Desktop icon from the official CodeBuddy CN 4.12.4 installer resource.
  codebuddy: { box: [0, 0, 96, 96], image: codebuddyDesktopIcon },
  // OpenClaw favicon, https://github.com/openclaw/openclaw/blob/main/ui/public/favicon.svg
  openclaw: {
    box: [0, 0, 120, 120],
    fillRule: "evenodd",
    paths: [
      "M60 10 C30 10 15 35 15 55 C15 75 30 95 45 100 L45 110 L55 110 L55 100 C55 100 60 102 65 100 L65 110 L75 110 L75 100 C90 95 105 75 105 55 C105 35 90 10 60 10Z M39 35a6 6 0 1 0 12 0a6 6 0 1 0-12 0zM69 35a6 6 0 1 0 12 0a6 6 0 1 0-12 0z",
      "M20 45 C5 40 0 50 5 60 C10 70 20 65 25 55 C28 48 25 45 20 45Z",
      "M100 45 C115 40 120 50 115 60 C110 70 100 65 95 55 C92 48 95 45 100 45Z",
    ],
  },
  // Pi favicon, https://pi.dev/favicon.svg
  pi: {"box":[0,0,560,560],"paths":["M420 280H280V140H0V0H420V280Z","M560 560H420V280H560V560Z","M140 560H0V140H140V280H280V420H140V560Z"]},
  // Google Antigravity one-color mark, https://www.antigravity.google/press
  antigravity: {"box":[0,0,180,180],"paths":["M144.248 149.062C151.748 154.688 162.998 150.938 152.685 140.625C121.748 110.625 128.31 28.125 89.8727 28.125C51.4352 28.125 57.9977 110.625 27.0602 140.625C15.8102 151.875 27.9977 154.688 35.4977 149.062C64.5602 129.375 62.6852 94.6875 89.8727 94.6875C117.06 94.6875 115.185 129.375 144.248 149.062Z"]},
  // Grok product mark from the official docs favicon, https://docs.grok.com/build
  grok: {"box":[53,53,406,406],"paths":["M210.484 312.759L343.465 210.383C349.984 205.364 359.302 207.322 362.408 215.117C378.758 256.231 371.454 305.64 338.925 339.563C306.397 373.487 261.137 380.927 219.768 363.983L174.577 385.803C239.394 432.008 318.104 420.581 367.289 369.251C406.303 328.564 418.386 273.104 407.088 223.091L407.19 223.198C390.807 149.726 411.218 120.359 453.03 60.3072C454.02 58.8833 455.01 57.4595 456 56L400.978 113.382V113.204L210.45 312.794","M183.042 337.641C136.519 291.294 144.54 219.567 184.236 178.203C213.59 147.59 261.683 135.096 303.666 153.464L348.755 131.75C340.632 125.627 330.221 119.042 318.275 114.414C264.277 91.2407 199.63 102.774 155.735 148.516C113.513 192.549 100.236 260.254 123.036 318.027C140.069 361.206 112.148 391.748 84.0229 422.575C74.0561 433.503 64.0553 444.431 56 456L183.007 337.677"]},
};
