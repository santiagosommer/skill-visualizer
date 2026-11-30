# Interface plan

## Goal

Make personal skill maintenance easier to scan and navigate. Preserve all existing features, the dark theme and local file safety.

## English interface

1. Inventory visible text, accessible labels, templates, errors and demo content.
2. Translate application text to English. Preserve user file content and metadata.
3. Use English date, number and sorting conventions.
4. Verify forms, errors and full workflows in an isolated demo.

## Information design

The requested Astra agent, with high reasoning effort, reviewed the existing code and proposed these changes.

1. Use five main sections: My skills, Projects, Instructions, Plugins & system and Retired. Remove repeated headings and navigation counts.
2. Label search by its actual section. Keep All, Favorites and Uncategorized as personal views. Put secondary filters in an inline disclosure. Keep active filters visible and removable.
3. Keep list rows concise. Show the name, a short description and useful source information. Preserve paths that distinguish instruction files.
4. Give each detail one primary action. Group secondary actions under More actions. Combine organization and source information in Details. Give History and Similar skills an explicit way back.
5. Expand the editor and hide the list while editing. Keep review, preview, cancel and unsaved status clear. Preserve drafts, conflict handling and shared-original warnings.
6. Place explanations where they affect a decision. Keep the scope limitation visible. Put extended scope conditions in a disclosure. Preserve duplicate suggestions during creation.
7. Restore focus and scroll after updates. Support tab arrows, Home and End. Use one main surface on small screens and a Sections control on phones.

## Verification

Run the automated suite. Use temporary demo files for browser checks. Inspect desktop and phone layouts, active filters, keyboard focus, editing, secondary actions and source details. Record observed results in VERIFICATION.md. Do not infer clinical effectiveness from these checks.
