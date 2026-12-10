import codebuddyDesktopIcon from "../assets/codebuddy-desktop.png?inline";
import workbuddyDesktopIcon from "../assets/workbuddy-desktop.png?inline";

export const vendorMarks = {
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
