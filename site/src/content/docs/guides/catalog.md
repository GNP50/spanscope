---
title: Many projects at once
description: Open a folder or an archive with the profiles of many projects, and compare their cases.
---

`cargo spanscope catalog` turns a folder, or a zip archive, into one report that lists every case of every project:

```sh
cargo spanscope catalog deliveries.zip --output report --open
```

`report/index.html` opens from the disk, without a server. It shows for each case the elapsed time before and after, the change, the runs, the functions, and the date. Search, filter by project, or select a heading to sort. The name of a case opens [its report](/spanscope/guides/report/), with the earlier profile as the baseline.

The elapsed time is the time during which at least one run was active, as in **Compare**. `n/d` means that there is no such time, and says why when you point at it: the case has one profile, the profile has no runs, or it could not be read.

## What to put in the folder

A project is a folder with a `manifest.json`. Folders and archives can be inside each other.

```json
{
  "progetto": "parser",
  "sistema": { "cpu": "Apple M4", "core": 10 },
  "profili": [
    { "caso": "large file", "prima": "profili/large-prima.json.gz", "dopo": "profili/large-dopo.json.gz" },
    { "caso": "startup", "profilo": "profili/startup.json.gz" }
  ]
}
```

| Key | Meaning |
| --- | --- |
| `progetto` | Name of the project. The name of the folder without it |
| `sistema` | Facts about the machine, compared between cases |
| `profili` | The cases. Each has `prima` and `dopo`, the profiles before and after a change, or only `profilo` |
| `caso` | Name of the case. Taken from the file without it |

Paths start from the manifest and stay in its folder. Other keys are ignored.

Without a manifest, or without `profili`, the names of the files make the pairs: `large-prima.json.gz` with `large-dopo.json.gz`, and `prima.json.gz` with `dopo.json.gz`. A folder called `profili` or `profiles` belongs to the project around it.

Two deliveries of the same project are both kept, and the report says so. `--list` prints what the command finds, without a report.

## Compare cases

Choose two or more rows, also of different projects, and select **Compare cases**. The change, the elapsed time, the allocated bytes, the functions with the most self time, and the insights are then side by side.

A note says when the cases differ in how the program was compiled, in the system, in the language, or in `sistema`. Their times are then not comparable. Cases of different projects do different work, so the page puts the changes first and never adds up or averages projects.

One recording of each version cannot tell a change from noise. For a decision, [record each version several times](/spanscope/guides/compare/).

## What it refuses

An archive can come from anyone. Its absolute paths, paths with `..`, and links are refused, and so are links inside a folder. There can be at most 4 archives inside each other, 32 folders inside each other in an archive, 100,000 files, 16 GiB decompressed over all archives, and 1 GiB for one profile.

What cannot be used is listed under **problems** in the report and in the messages of the command. The other cases are still there.

Only one parsed profile is in memory at a time. Each case is a page of its own with its profiles inside, so the report is much larger than compressed profiles: allow 1.5 MB for each case, plus its profiles uncompressed. Profiles above `--inline-limit-mib` (50) are copied beside the page, which asks for them.
