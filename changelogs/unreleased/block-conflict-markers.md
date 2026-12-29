# A conflict in a nested block can be settled by hand

When both sides of a merge changed the same nested block of an issue's
frontmatter, the conflict is written the way git writes one: each marker on its
own line and the whole block of each side between them. Keeping one side is
enough. Before, the lines of a side were folded onto one.
