// @vitest-environment happy-dom
import { afterEach, expect, it } from "vitest";
import { CHAT_BACKGROUND_OPACITY_DEFAULT } from "../../settings/model/appearance";
import { saveProjectChatBackgroundSettings } from "../../projects/model/projectChatBackground";
import { assistantBackgroundKey, assistantChatBackground } from "./assistantBackground";

afterEach(() => localStorage.clear());

it("always shows an Assistant's background as a dimmed Haze", () => {
  expect(assistantChatBackground("a")).toBeNull();
  saveProjectChatBackgroundSettings(assistantBackgroundKey("a"), {
    path: "/bg/assistant.png",
    emptyOpacity: 0.6,
    sessionOpacity: 0.5,
    scope: "empty",
    effect: "dither",
  });
  expect(assistantChatBackground("a")).toEqual({
    path: "/bg/assistant.png",
    emptyOpacity: CHAT_BACKGROUND_OPACITY_DEFAULT,
    sessionOpacity: CHAT_BACKGROUND_OPACITY_DEFAULT,
    scope: "all",
    effect: "gradient-blur",
  });
});
