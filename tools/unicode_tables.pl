#!/usr/bin/env perl
# Writes src/unicode/tables.rs from the Unicode data that comes with Perl:
# perl tools/unicode_tables.pl > src/unicode/tables.rs && rustfmt --edition 2024 src/unicode/tables.rs
use strict;
use warnings;
use charnames ();
use Unicode::UCD qw(prop_invmap prop_value_aliases);

my $version = Unicode::UCD::UnicodeVersion();
print <<"END";
//! Properties of characters from Unicode $version. Written by
//! `tools/unicode_tables.pl`; the data is under the license in
//! `LICENSE-UNICODE`.

use super::BidiClass::{self, *};
use super::Joining;

END

# Ranges as pairs of the first character and the value, up to the next pair.
sub ranges {
    my ($doc, $name, $type, $property, $convert) = @_;
    my ($starts, $values) = prop_invmap($property);
    my ($last, @lines) = ("");
    for my $i (0 .. $#$starts) {
        last if $starts->[$i] > 0x10ffff;
        my $value = $convert->($values->[$i]);
        next if $value eq $last;
        push @lines, sprintf("(0x%x, %s),", $starts->[$i], $value);
        $last = $value;
    }
    printf "/// %s\npub(super) static %s: [(u32, %s); %d] = [%s];\n\n",
        $doc, $name, $type, scalar(@lines), join("", @lines);
}

sub prop_order {
    my ($name) = @_;
    my @names = prop_value_aliases("Canonical_Combining_Class", $name);
    my ($number) = grep { /^\d+$/ } @names;
    return $number;
}

sub short {
    my ($property, $value) = @_;
    return (prop_value_aliases($property, $value))[0];
}

ranges("The part each character plays in text with mixed directions.",
    "BIDI_CLASSES", "BidiClass", "Bidi_Class", sub { short("Bidi_Class", $_[0]) });

my %joining = (U => "None", R => "Right", L => "Left", D => "Dual", C => "Causing", T => "Transparent");
ranges("How characters connect to their neighbours.",
    "JOINING", "Joining", "Joining_Type", sub { "Joining::" . $joining{short("Joining_Type", $_[0])} });

ranges("The script of each character as its four letter code in lowercase.",
    "SCRIPTS", "[u8; 4]", "Script", sub { '*b"' . lc(short("Script", $_[0])) . '"' });

# The numbers are combining classes: marks with a lower one come first.
ranges("The order of marks on the same letter. Zero is for everything else.",
    "MARK_ORDER", "u8", "Canonical_Combining_Class", sub { $_[0] =~ /^\d+$/ ? $_[0] : prop_order($_[0]) });

# Characters that are exchanged for another one in text from right to left.
{
    my ($starts, $values) = prop_invmap("Bidi_Mirroring_Glyph");
    my @lines;
    for my $i (0 .. $#$starts) {
        next if ref $values->[$i] || $values->[$i] !~ /^\d+$/ || $values->[$i] == 0;
        my $end = $i < $#$starts ? $starts->[$i + 1] : $starts->[$i] + 1;
        for my $c ($starts->[$i] .. $end - 1) {
            push @lines, sprintf("('\\u{%x}', '\\u{%x}'),", $c, $values->[$i] + $c - $starts->[$i]);
        }
    }
    printf "/// Characters and their mirror images.\npub(super) static MIRRORED: [(char, char); %d] = [%s];\n\n",
        scalar(@lines), join("", @lines);
}

# Pairs of characters that are the same as a single one.
{
    my ($starts, $values, $format) = prop_invmap("Decomposition_Mapping");
    my ($excluded) = prop_invmap("Full_Composition_Exclusion");
    my @lines;
    for my $i (0 .. $#$starts) {
        my $value = $values->[$i];
        next unless ref $value;
        my $c = $starts->[$i];
        next if chr($c) =~ /\p{Full_Composition_Exclusion}/ || chr($c) !~ /\p{Decomposition_Type=Canonical}/;
        # The table has complete decompositions. The last step is wanted here.
        my @parts = @$value;
        my $last = pop @parts;
        require Unicode::Normalize;
        my $first = Unicode::Normalize::NFC(join("", map { chr } @parts));
        next if length($first) != 1;
        push @lines, [ord($first), $last, $c];
    }
    @lines = sort { $a->[0] <=> $b->[0] || $a->[1] <=> $b->[1] } @lines;
    printf "/// Two characters and the one that means the same.\npub(super) static COMPOSED: [(char, char, char); %d] = [%s];\n",
        scalar(@lines), join("", map { sprintf("('\\u{%x}', '\\u{%x}', '\\u{%x}'),", @$_) } @lines);
}
