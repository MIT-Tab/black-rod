use super::*;

#[test]
fn front_matter_is_removed_and_title_kept() {
    let (title, body) = front_matter("---\ntitle: APDA Bylaws\n---\n\nText\n");
    assert_eq!(title, Some("APDA Bylaws"));
    assert_eq!(body, "\nText\n");
    assert_eq!(front_matter("No front matter"), (None, "No front matter"));
}

#[test]
fn blocks_ignore_formatting_and_number_ordered_items() {
    let markdown = "---\ntitle: T\n---\n\nArticle I\n=========\n\nThe **body** shall\nmeet.\n\n1. First\n2. Second\n\n- Loose\n";
    let blocks = blocks(markdown);
    let texts: Vec<_> = blocks.iter().map(|block| block.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "Article I",
            "The body shall meet.",
            "1. First",
            "2. Second",
            "Loose"
        ]
    );
    assert!(blocks[0].heading);
    assert!(!blocks[1].heading);
    assert_eq!(
        blocks,
        super::blocks(
            "Article I\n---\n\nThe *body* shall meet.\n\n1. First\n1. Second\n\n* Loose\n"
        )
        .into_iter()
        .map(|block| Block {
            heading: block.heading && block.text == "Article I",
            ..block
        })
        .collect::<Vec<_>>()
    );
}

#[test]
fn titles_split_proposers_and_editorial_notes() {
    assert_eq!(
        title("Proposal: Reaffiliation Amendment (keep -OTY points) - Perry and Andrew"),
        Title {
            title: "Reaffiliation Amendment (keep -OTY points)".to_owned(),
            proposer: Some("Perry and Andrew".to_owned()),
            editorial: false,
        }
    );
    assert_eq!(
        title("Editorial: Fill in the Dino definition"),
        Title {
            title: "Fill in the Dino definition".to_owned(),
            proposer: None,
            editorial: true,
        }
    );
    assert_eq!(title("Add USUDC semifinal autoqual").proposer, None);
}

#[test]
fn notes_link_sources_and_drop_trailers() {
    let html = render_note(
        "Adds rules.\n\nSource: Internet Archive capture of the page, captured 2005-06-21: https://web.archive.org/web/2005/http://apdaweb.org/x\nDocumentation:\n- Agenda: https://docs.google.com/document/d/abc/edit\n\nCo-Authored-By: Someone <a@b.c>\n",
    );
    assert!(html.contains(
        r#"Source: <a href="https://web.archive.org/web/2005/http://apdaweb.org/x">Internet Archive capture of the page, captured 2005-06-21</a>"#
    ));
    assert!(html.contains(
        r#"<a href="https://docs.google.com/document/d/abc/edit">proposal document</a>"#
    ));
    assert!(html.contains("<li>"));
    assert!(!html.contains("Co-Authored"));
}

#[test]
fn markdown_rendering_escapes_html_and_unsafe_links() {
    let html =
        render_markdown("# Title\n\n<script>alert(1)</script>\n\n[x](javascript:alert(1))\n");
    assert!(html.contains("<h2>Title</h2>"));
    assert!(!html.contains("<script>"));
    assert!(html.contains("&lt;script&gt;"));
    assert!(html.contains(r##"<a href="#">x</a>"##));
}

#[test]
fn slugs_are_readable() {
    assert_eq!(
        slug("2026-03-29", "Virtual Dino Judges"),
        "2026-03-29-virtual-dino-judges"
    );
    assert_eq!(
        slug(
            "2001-02-03",
            "Bylaws of the incorporated APDA, Inc. (successor)"
        ),
        "2001-02-03-bylaws-of-the-incorporated-apda-inc"
    );
    assert_eq!(slug("2020-01-01", "—"), "2020-01-01");
}

fn doc(lines: &[&str]) -> Vec<Block> {
    lines
        .iter()
        .map(|line| match line.strip_prefix("# ") {
            Some(text) => Block {
                heading: true,
                text: text.to_owned(),
            },
            None => Block {
                heading: false,
                text: (*line).to_owned(),
            },
        })
        .collect()
}

#[test]
fn comparison_marks_words_and_groups_by_section() {
    let old = doc(&[
        "# Section 2.03 Dues",
        "Dues shall be paid in December.",
        "# Section 2.04 Taxes",
        "Hosts pay $7 per team.",
        "Old clause.",
    ]);
    let new = doc(&[
        "# Section 2.03 Dues",
        "Dues shall be paid in January.",
        "# Section 2.04 Taxes",
        "Hosts pay $7 per team.",
        "A new clause about size taxes.",
    ]);
    let comparison = compare(&old, &new);
    assert!(!comparison.rewritten);
    let headings: Vec<_> = comparison
        .sections
        .iter()
        .map(|section| section.heading.as_str())
        .collect();
    assert_eq!(headings, ["Section 2.03 Dues", "Section 2.04 Taxes"]);
    assert_eq!(
        comparison.sections[0].blocks[0].html,
        "Dues shall be paid in <del>December.</del> <ins>January.</ins>"
    );
    let kinds: Vec<_> = comparison.sections[1]
        .blocks
        .iter()
        .map(|block| block.kind)
        .collect();
    assert_eq!(kinds, ["removed", "added"]);
    assert_eq!(comparison.words_added, 7);
    assert_eq!(comparison.words_removed, 3);
}

#[test]
fn comparison_labels_numbered_paragraphs_without_headings() {
    let old = doc(&[
        "Section 1.01 Location. The office is at Columbia.",
        "Section 1.02 Books. Kept at Princeton.",
    ]);
    let new = doc(&[
        "Section 1.01 Location. The office is at Columbia.",
        "Section 1.02 Books. Kept at Princeton University.",
    ]);
    let comparison = compare(&old, &new);
    assert_eq!(comparison.sections[0].heading, "Section 1.02 Books");
}

#[test]
fn comparison_escapes_text() {
    let old = doc(&["A <b> rule", "Same", "Same 2", "Same 3", "Same 4"]);
    let new = doc(&["A <i> rule", "Same", "Same 2", "Same 3", "Same 4"]);
    let html = &compare(&old, &new).sections[0].blocks[0].html;
    assert!(html.contains("&lt;b&gt;"));
    assert!(!html.contains("<b>"));
}

#[test]
fn mostly_new_text_is_treated_as_a_rewrite() {
    let old = doc(&["One", "Two", "Three", "Four", "Five", "Six"]);
    let new = doc(&["Alpha", "Beta", "Gamma", "Delta", "Epsilon", "Six"]);
    let comparison = compare(&old, &new);
    assert!(comparison.rewritten);
    assert!(comparison.sections.is_empty());
}

#[test]
fn comparison_ignores_paragraph_layout_changes() {
    let old = doc(&[
        "Section 2.03 Dues.",
        "A. Annual Dues. The membership may determine the amount of dues.",
        "Section 2.04 Taxes. Hosts pay $7 per team.",
    ]);
    let new = doc(&[
        "# Section 2.03 Dues.",
        "# A. Annual Dues.",
        "The membership may determine the amount of dues.",
        "Section 2.04 Taxes. Hosts pay $8 per team.",
    ]);
    let comparison = compare(&old, &new);
    assert!(!comparison.rewritten);
    assert_eq!(comparison.sections.len(), 1);
    assert_eq!(comparison.sections[0].heading, "Section 2.04 Taxes");
    assert_eq!(
        comparison.sections[0].blocks[0].html,
        "Section 2.04 Taxes. Hosts pay <del>$7</del> <ins>$8</ins> per team."
    );
}

#[test]
fn whole_removed_paragraphs_stand_alone() {
    let old = doc(&["Keep one.", "Drop this rule entirely.", "Keep two."]);
    let new = doc(&["Keep one.", "Keep two."]);
    let comparison = compare(&old, &new);
    let blocks = &comparison.sections[0].blocks;
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].kind, "removed");
    assert_eq!(blocks[0].html, "<del>Drop this rule entirely.</del>");
}

#[test]
fn votes_are_read_from_firm_statements_only() {
    assert_eq!(
        vote(
            "Abolishes NOTY.\n\nAlex Gordon's proposal passed 21-6 at the April 29, 2021 meeting.\n"
        )
        .as_deref(),
        Some("Passed 21–6")
    );
    assert_eq!(
        vote("Passed at the August 15, 2021 meeting, 18-4-3 (option 2).").as_deref(),
        Some("Passed 18–4, 3 abstaining")
    );
    assert_eq!(
        vote("Board proposal, passed 28-0-0 at the December 5, 2021 APDA meeting.").as_deref(),
        Some("Passed 28–0")
    );
    assert_eq!(
        vote("Passed unanimously at the Hopkins meeting of September 12, 2008.").as_deref(),
        Some("Passed unanimously")
    );
    assert_eq!(
        vote("Passed by a two-thirds vote at the Rutgers meeting in February 2016.").as_deref(),
        Some("Passed by a two-thirds vote")
    );
    assert_eq!(
        vote("Passed at the Harvard meeting in October 2015, according to the minutes.").as_deref(),
        Some("Passed")
    );
    assert_eq!(
        vote("Matt Scarola's amendment passed 24-4 at Harvard. At the same meeting a Trustee vote failed 16-13.").as_deref(),
        Some("Passed 24–4")
    );
    assert_eq!(
        vote("Likely the board proposal, which passed 22-0-0 at the October 10, 2021 meeting."),
        None
    );
    assert_eq!(
        vote(
            "This may relate to the proposal (passed 28-0-0 on August 15, 2021), but that isn't confirmed."
        ),
        None
    );
    assert_eq!(
        vote("Restores items that had passed but were missing from the text."),
        None
    );
    assert_eq!(
        vote("No minutes were posted, so the vote isn't recorded."),
        None
    );
    assert_eq!(
        vote("Adds a rule.\n\nSource: notes: https://example.com/passed-21-6\n"),
        None
    );
}

#[test]
fn trailing_proposer_names_leave_titles() {
    assert_eq!(
        without_proposer(
            "Food at Saturday/Sunday Tournaments Raina Batra (Amherst)",
            "Raina Batra"
        ),
        "Food at Saturday/Sunday Tournaments"
    );
    assert_eq!(
        without_proposer("Judge Amendment", "Julia Rubas"),
        "Judge Amendment"
    );
    assert_eq!(
        without_proposer("Raina Batra Award for Service", "Raina Batra"),
        "Raina Batra Award for Service"
    );
}
