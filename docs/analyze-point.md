# Explain a figure

Why did sales go up in March? Why is one region unlike the others? BIcraft looks through the other fields of the model
and ranks those that say the most about the point you picked.

It is BIcraft's own method. Its ranking can differ from Power BI's, and it shows what goes together, not what causes
what.

## Explain a point

1. Right-click a bar, a point or a slice.
2. Choose **Analyze this point**. A window lists the fields, the most telling first.
3. **Add the explanation as a visual**, in the same menu, puts a chart of the best one on the page. One Undo takes it
   away.

| The visual's axis | The question it answers |
|---|---|
| A date or a number | what moved between the point before and this one |
| Names | how the split of this point differs from the others' |

A month written as a text ("March") counts as a name. To know what moved since the month before, put a column of dates on the
axis.

The score goes from 0 to 1. For a change, 1 means that one value of the field carries the whole movement. For names,
0 means the same split as the others, 1 nothing in common with them.

The filters of the page, your slicers and the relationships of the model all count.

## Explain an anomaly

On a line chart that has **Find anomalies**, right-click a point out of the expected range and choose
**Explain the anomaly**. Fields are ranked by how much of the gap they carry.

## Settings

From the command palette (Ctrl+Shift+P), or for an agent (`visual.analyze`), the same analysis takes these. An agent also
names the `page`, the `visual` and the `point`, such as `[{"c": 0, "v": "North"}]`: the value `North` of the visual's first field.

| Setting | Does | At first |
|---|---|---|
| `kind` | `change` or `distribution` | by the axis, as above |
| `fields` | the fields to look at | every visible column |
| `measure` | another measure to explain | the visual's first |
| `bins` | how many ranges a decimal column is cut into; 0 leaves it out | 5 |
| `pairs` | also tries the best fields two by two | no |
| `top` | how many explanations are listed | 10 |

## The key influencers visual

Power BI's **Key influencers** visual is computed by Power BI's own models. BIcraft shows its outline and says that it
does not reproduce the figures. `bicraft-cli render Sales.pbix --key-influencers estimate --out pages/` draws BIcraft's
own estimate in its place, marked as such. When the visual's counts are on, **Sort by** under the list puts the influencers in
the order of their impact or of their count.

## Limits

- The first point of a date axis has nothing before it to compare with, so it is refused.
- A field with more than 100 values under the point is left out, unless it holds numbers. The answer lists what was
  left out and why.
- A field that only says the point again (the quarter of a month, the key of a product) can come first: read the next one, or
  name the fields to look at.
- It looks at 40 fields at most, for 60 seconds at most.

How each score is worked out: [the analysis](dev/analyze-point.md) and [key influencers](dev/key-influencers.md).
