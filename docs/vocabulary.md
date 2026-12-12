# MyVoice dictionary

Open **Dictionary**. Choose the kind of entry first:

- **Hint** gives the local recognizer a spelling *before* transcription. It can help with an unusual name, but it cannot force that spelling. It never creates a replacement. Keep hints short and non-sensitive: the bundled engine only accepts `--prompt`, so hints can be visible in the local process list while transcribing. Leave this list empty to send no prompt.
- **Alias** replaces one exact phrase after recognition. For example, enter `my voyce` and `MyVoice`. To cover another spelling, add another alias with the same output.
- **Snippet** expands a phrase such as `insert closing` to literal text, including line breaks, indentation, `$` and `=`. Nothing is executed. Aliases, snippets and editor corrections are never sent as hints.

Match whole phrases, ignoring case, without normalizing Unicode. Punctuation in an entry is literal. For example, `[A+B]` matches `([a+b])` but not `x[A+B]`. The longest match at the same starting point wins. Output is never matched again. Structured replacements keep their exact contents even with writing options enabled. Surrounding punctuation is not part of the match unless included in the phrase.

**Preview** shows what MyVoice would do to typed recognizer output using the current writing options. It does not run recognition, predict the effect of a hint, or change the transcript. Use the plain transcript for multiline text; timed captions are processed per segment and collapse whitespace.

Type a sample under **Try a phrase**. A valid draft is included in the preview, but only **Add alias**, **Add snippet** or **Add hint** changes the dictionary. **Clear draft** discards the input. **Delete** removes the corresponding entry. To change a spelling, delete the old entry and add the new one.

## Learn one edit

1. In **Dictate**, turn on **Learn from edits** before correcting a word. It starts off every session. The starting point is the current editor text, or a new transcript when it arrives.
2. Change one spelling, for example `Call Zoe` to `Call Zoë`. Choose **Review edit**. MyVoice compares the two editor texts only when asked. It does not inspect other apps, watch global typing or read the clipboard to infer corrections.
3. Check `Zoe → Zoë`. **Decline** keeps your edit but creates no rule. **Save alias** makes a case-insensitive rule for future transcripts, not a recognition hint. The full edit and proposed rule are not saved by review. Transcript history, if enabled, is independent.
4. **Undo alias** removes the last accepted alias before another dictionary change. You can always remove an accepted rule via **Dictionary → Alias → Delete**. Neither action rewrites the editor or previous transcripts.

Review skips ambiguous changes: several words, insertions, deletions, repeated source words, changes to spacing or surrounding punctuation, digits, common English number words and words already used by a rule. It is a conservative spelling check, not a detector for all sensitive text or all written numbers. Review the proposal before accepting. After an inconclusive review or a decline, make a new edit before reviewing again. Editing again invalidates a pending proposal. Clearing, loading another transcript or turning learning off discards the previous comparison.

## Moving a dictionary

**Dictionary → Files → Export** writes a new UTF-8 JSON file. Existing files are never replaced. The file contains only the dictionary, including accepted aliases and older line rules. Dictionary contents and the local profile are plain text. Share only after reading the file.

**Import** reads and validates a file locally. Check the preview, especially any hints. **Confirm merge** adds all entries; **Cancel** adds none. A malformed file, unknown version or field, duplicate key, duplicate hint, or duplicate phrase within the file or against the current dictionary blocks the merge. Hint names and replacement phrases are separate lists. Phrase collisions ignore case and include older spellings and snippets. Overlapping phrases of different lengths are allowed.

Example file:

```json
{
  "version": 1,
  "rules": "",
  "vocabulary": {
    "hints": ["Zélie"],
    "aliases": [{"phrase": "my voyce", "text": "MyVoice"}],
    "snippets": [{"phrase": "insert closing", "text": "Thanks,\n  The team"}]
  }
}
```

Use nonblank phrases without leading or trailing spaces. A phrase is at most 256 UTF-8 bytes. Hints together have a 200-byte budget including `, ` separators; MyVoice rejects overflow instead of truncating it. A dictionary supports up to 512 replacement phrases and 16 KiB per nonblank output. Only snippets allow tabs and line feeds. Dictionary files and the combined export must fit in 1 MiB. Expansion beyond 16 MiB of replacements stops with an error.

**Settings → Personal dictionary** still accepts `phrase, alternative = output`. Existing profiles keep their original line text, matching behavior and settings. Line outputs are trimmed and passed through writing options as before. Changes to these lines require **Apply rules**. Resolve legacy duplicates or empty replacements before adding new entries or transferring the dictionary. The command-line `--dictionary` option still takes line rules, not a profile or a JSON export.
