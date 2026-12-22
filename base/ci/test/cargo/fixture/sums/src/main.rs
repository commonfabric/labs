fn main() {
    println!("{}", sums::add(1, 2));
}

#[cfg(test)]
mod tests {
    #[test]
    fn runs() {
        sums::log("runs");
    }
}
