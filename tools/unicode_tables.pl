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
use super::{Joining, Mark, Syllabic, sides::*};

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

my %mark = (Mn => "NonSpacing", Me => "Enclosing", Mc => "Spacing");
ranges("Which characters are marks on the one before them.",
    "MARKS", "Mark", "General_Category", sub { "Mark::" . ($mark{short("General_Category", $_[0])} // "No") });

ranges("What characters do in a syllable.",
    "SYLLABIC", "Syllabic", "Indic_Syllabic_Category", sub { "Syllabic::" . ($_[0] =~ tr/_//dr) });

# The order on the page does not matter.
ranges("The sides of a letter on which marks are.",
    "SIDES", "u8", "Indic_Positional_Category", sub {
        my @sides = map { uc } grep { !/^(And|NA|Visual|Order)$/ } split /_/, $_[0];
        return "0" if !@sides || $_[0] eq "Visual_Order_Left";
        return join(" | ", @sides);
    });

ranges("Which characters are pictures that can be part of a larger one.",
    "PICTURES", "bool", "Extended_Pictographic", sub { $_[0] =~ /^Y/ ? "true" : "false" });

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
    require Unicode::Normalize;
    my ($starts, $values, $format) = prop_invmap("Decomposition_Mapping");
    my (@lines, @excluded, @same);
    for my $i (0 .. $#$starts) {
        my $value = $values->[$i];
        my $c = $starts->[$i];
        # Characters in a row can stand for others in a row.
        if (!ref $value && $value =~ /^\d+$/ && $value != 0) {
            my $end = $i < $#$starts ? $starts->[$i + 1] : $c + 1;
            for my $k ($c .. $end - 1) {
                next if chr($k) !~ /\p{Decomposition_Type=Canonical}/;
                push @same, [$k, $value + $k - $c];
            }
        }
        next unless ref $value;
        next if chr($c) !~ /\p{Decomposition_Type=Canonical}/;
        # The table can have complete decompositions. The last step is wanted here.
        my @parts = @$value;
        my $last = pop @parts;
        push @same, [$c, $last] if !@parts;
        my $first = join("", map { chr } @parts);
        $first = Unicode::Normalize::NFC($first) if @parts > 1;
        next if length($first) != 1;
        my $line = [ord($first), $last, $c];
        push @{chr($c) =~ /\p{Full_Composition_Exclusion}/ ? \@excluded : \@lines}, $line;
    }
    my $print = sub {
        my ($doc, $name, @lines) = @_;
        printf "/// %s\npub(super) static %s: [(char, char, char); %d] = [%s];\n",
            $doc, $name, scalar(@lines), join("", map { sprintf("('\\u{%x}', '\\u{%x}', '\\u{%x}'),", @$_) } @lines);
    };
    $print->("Two characters and the one that means the same.",
        "COMPOSED", sort { $a->[0] <=> $b->[0] || $a->[1] <=> $b->[1] } @lines);
    print "\n";
    $print->("The same for characters that are only taken apart, never put together.",
        "SPLIT", @excluded);
    printf "\n/// Characters that are there twice, and the better one.\npub(super) static SAME: [(char, char); %d] = [%s];\n",
        scalar(@same), join("", map { sprintf("('\\u{%x}', '\\u{%x}'),", @$_) } sort { $a->[0] <=> $b->[0] } @same);
}

# Characters for the shapes of Arabic letters, which old fonts need.
{
    my (%forms, %by_form, @pairs);
    my @order = qw(isolated final initial medial);
    for my $c (0xfb50 .. 0xfdff, 0xfe70 .. 0xfefc) {
        my $info = Unicode::UCD::charinfo($c) or next;
        my ($form, @parts) = split " ", $info->{decomposition};
        $form = ($form // "") =~ s/[<>]//gr;
        next unless grep { $_ eq $form } @order;
        @parts = map { hex } @parts;
        next if $parts[0] == 0x20;
        if (@parts == 1) {
            $forms{$parts[0]}{$form} //= $c;
        } elsif (@parts == 2) {
            push @pairs, [$c, $form, @parts];
        }
    }
    my @lines = map {
        my $letter = $_;
        my @shapes = map { sprintf("'\\u{%x}'", $forms{$letter}{$_} // 0) } @order;
        sprintf("('\\u{%x}', [%s]),", $letter, join(", ", @shapes));
    } sort { $a <=> $b } keys %forms;
    printf "\n/// Letters of Arabic and their isolated, final, initial and medial shapes. Zero\n/// is for those that they do not have.\npub(super) static ARABIC_SHAPES: [(char, [char; 4]); %d] = [%s];\n",
        scalar(@lines), join("", @lines);

    # The ones that old fonts really use.
    my %used = map { $_ => 1 } (0xfc08, 0xfc0e, 0xfc12, 0xfc32, 0xfc3f .. 0xfc42, 0xfc44, 0xfc4e,
        0xfc6a, 0xfc6d, 0xfc6f, 0xfc70, 0xfc73, 0xfc75, 0xfc86, 0xfc8f, 0xfc91, 0xfc94,
        0xfc9c .. 0xfc9f, 0xfca1 .. 0xfca4, 0xfca8, 0xfcaa, 0xfcac, 0xfcb0, 0xfcc9 .. 0xfcd3,
        0xfcd5, 0xfcda .. 0xfcdd, 0xfd30, 0xfef5 .. 0xfefc);
    my @ligatures;
    for (@pairs) {
        my ($c, $form, $first, $second) = @$_;
        next unless $used{$c};
        # A ligature that connects to the left starts with an initial shape, and so on.
        my $start = $form eq "final" ? "medial" : "initial";
        my $end = $form eq "initial" ? "medial" : "final";
        push @ligatures, [$forms{$first}{$start}, $forms{$second}{$end}, $c];
    }
    printf "\n/// Two shapes next to each other, and the ligature for them.\npub(super) static ARABIC_LIGATURES: [(char, char, char); %d] = [%s];\n",
        scalar(@ligatures),
        join("", map { sprintf("('\\u{%x}', '\\u{%x}', '\\u{%x}'),", @$_) }
            sort { $a->[0] <=> $b->[0] || $a->[1] <=> $b->[1] } @ligatures);
}
